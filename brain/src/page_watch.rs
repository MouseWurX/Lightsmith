// Watching web pages ("Watch web pages", More tools): page-watch.js. The chat's watch_page tool keeps up to 20 pages on
// a list (page-watches.json in the data folder); every few hours each page is read again, and when the part the person
// cares about has changed a `reminder` event says what it said before and now. A routine's "Web page changes" start
// uses the same check (routine_run.rs).
//
// The part is found by the words next to it ("Price", "Latest release"); without words the whole page is compared, by
// its SHA-256. Only the page's address goes out, as with fetch_page. Addresses on the home network are refused, at
// every redirect too. The list is changed under a lock and read again before each save, so a page removed while it is
// being read stays removed.

use crate::agent::web::{is_private_host, Url, UA};
use crate::agent::{jsre, self_help};
use crate::js::{self, truthy};
use crate::outside::{Cut, Fetch};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const MAX_WATCHES: usize = 20;
/// How often the list is looked at for pages that are due.
pub const LOOK_EVERY: Duration = Duration::from_secs(5 * 60);
const MAX_PAGE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_HOPS: usize = 5;
/// How long one page may take, redirects and all.
const PAGE_LIMIT: Duration = Duration::from_secs(30);
/// How much of a page without words to find is kept to show.
const SNIP: usize = 300;

pub const OFF: &str = "Watching web pages is off. It can be turned on in Settings, Tools, Watch web pages.";

pub(crate) fn file(cfg: &Value) -> PathBuf {
    Path::new(&js::string_or_empty(cfg.get("dataDir"))).join("page-watches.json")
}

pub(crate) fn load(cfg: &Value) -> Vec<Value> {
    js::read_json(&file(cfg)).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// Changes the list as one step: `f` gets it as it is now; the list is saved when it answers true.
pub(crate) fn change(cfg: &Value, f: impl FnOnce(&mut Vec<Value>) -> bool) -> Result<(), String> {
    let p = file(cfg);
    crate::saving::one_writer(&p, || {
        let mut list = load(cfg);
        if !f(&mut list) {
            return Ok(());
        }
        list.truncate(MAX_WATCHES);
        crate::saving::save_json(&p, &Value::Array(list), 1).map_err(|e| e.to_string())
    })
}

/// htmlToText: a page's words, tags taken out.
fn html_to_text(html: &str) -> String {
    let mut t = html.to_string();
    for (from, to) in [
        (r"<script[\s\S]*?</script>", " "),
        (r"<style[\s\S]*?</style>", " "),
        (r"<noscript[\s\S]*?</noscript>", " "),
        (r"<(br|/p|/div|/li|/h\d|/tr)>", "\n"),
        (r"<[^>]+>", " "),
    ] {
        t = jsre::replace(from, "gi", &t, to);
    }
    // &amp; last, so "&amp;lt;" stays the words "&lt;".
    for (from, to) in [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")] {
        t = t.replace(from, to);
    }
    js::trim(&t).to_string()
}

/// Runs `f` with a cut that ends its requests when `stop` says so or the time (if there is a limit) is up.
pub(crate) fn within<T>(limit: Option<Duration>, stop: &(dyn Fn() -> bool + Sync), f: impl FnOnce(&Arc<Cut>) -> T) -> T {
    let cut = Cut::new();
    std::thread::scope(|sc| {
        let (done, ended) = channel::<()>();
        let c = cut.clone();
        sc.spawn(move || {
            let end = limit.map(|l| Instant::now() + l);
            while matches!(ended.recv_timeout(Duration::from_millis(50)), Err(RecvTimeoutError::Timeout)) {
                if stop() || end.is_some_and(|e| Instant::now() >= e) {
                    return c.cut();
                }
            }
        });
        let r = f(&cut);
        drop(done);
        r
    })
}

/// readPage: a page as plain text. Redirects are followed by hand, so every address on the way is checked.
pub fn read_page(fetch: &dyn Fetch, url: &str, stop: &(dyn Fn() -> bool + Sync)) -> Result<String, String> {
    let mut u = Url::parse(url).ok_or("Invalid URL")?;
    within(Some(PAGE_LIMIT), stop, |cut| {
        let slow = |e: String| if cut.is_cut() && !stop() { "The page took too long to answer.".to_string() } else { e };
        let mut hops = 0;
        let mut res = loop {
            if !["http:", "https:"].contains(&u.protocol().as_str()) {
                return Err("Only http and https pages can be watched.".into());
            }
            if is_private_host(u.hostname()) {
                return Err("Addresses on the home network aren't watched.".into());
            }
            let res = fetch.open_web("GET", &u.href(), &[("user-agent".into(), UA.into())], cut).map_err(slow)?;
            let next = (300..400).contains(&res.status).then(|| res.header("location").unwrap_or("").to_string()).filter(|l| !l.is_empty());
            let Some(next) = next else { break res };
            if hops >= MAX_HOPS {
                return Err("That page redirects too many times.".into());
            }
            hops += 1;
            u = Url::join(&next, &u).ok_or("Invalid URL")?;
        };
        if !(200..300).contains(&res.status) {
            return Err(format!("The page answered {}.", res.status));
        }
        let kind = res.header("content-type").unwrap_or("").to_string();
        if !["text", "html", "json", "xml"].iter().any(|k| kind.contains(k)) {
            return Err(format!("That link is a {}, not a page.", if kind.is_empty() { "file" } else { &kind }));
        }
        let mut raw = Vec::new();
        (&mut res.body).take(MAX_PAGE_BYTES).read_to_end(&mut raw).map_err(|e| slow(e.to_string()))?;
        let raw = String::from_utf8_lossy(&raw).into_owned();
        Ok(if kind.contains("html") || kind.contains("xml") { html_to_text(&raw) } else { raw })
    })
}

/// partOf: the words from the first place `find` stands on the page, so "Price" gives "Price $129.99 In stock"; with
/// no `find`, the page's start and the whole page's hash. None when `find` isn't there.
fn part_of(text: &str, find: &str) -> Option<(String, String)> {
    let t = js::squash_space(text);
    let t = js::trim(&t);
    let w = js::trim(find);
    if w.is_empty() {
        return Some((js::slice(t, SNIP), crate::hash::sha256_hex(t.as_bytes())));
    }
    // Lower case can change how long a letter is, so the place is found character by character.
    let want = w.to_lowercase();
    let at = t.char_indices().map(|(i, _)| i).find(|&i| starts_with_lower(&t[i..], &want))?;
    Some((js::trim(&js::slice(&t[at..], js::len16(w) + 160)).to_string(), String::new()))
}

fn starts_with_lower(t: &str, want: &str) -> bool {
    let mut low = t.chars().flat_map(char::to_lowercase);
    want.chars().all(|c| low.next() == Some(c))
}

/// One check of one watch: the watch as it is now, and what changed.
pub struct Checked {
    pub watch: Value,
    /// What the part said before and says now, when it changed.
    pub changed: Option<(String, String)>,
    /// Why it couldn't be checked ("" when it could).
    pub problem: String,
}

/// checkWatch: reads the watch's page again. The first look only notes what it says.
pub fn check(fetch: &dyn Fetch, watch: &Value, now: f64, stop: &(dyn Fn() -> bool + Sync)) -> Checked {
    let s = |k: &str| js::string_or_empty(watch.get(k));
    let mut w = watch.clone();
    w["checked"] = js::num(now);
    let failed = |mut w: Value, kept: String, problem: String| {
        w["problem"] = json!(js::slice(&kept, 160));
        Checked { watch: w, changed: None, problem }
    };
    let text = match read_page(fetch, &s("url"), stop) {
        Ok(t) => t,
        Err(e) => return failed(w, e.clone(), e),
    };
    let Some((part, whole)) = part_of(&text, &s("find")) else {
        let find = s("find");
        return failed(w, format!("\"{find}\" isn't on the page now"), format!("\"{find}\" isn't on the page."));
    };
    let (part_was, whole_was) = (s("part"), s("whole"));
    w["part"] = json!(part);
    w["whole"] = json!(whole);
    w["problem"] = json!("");
    let same = if whole_was.is_empty() && whole.is_empty() { part_was == part } else { whole_was == whole };
    if same || (part_was.is_empty() && whole_was.is_empty()) {
        return Checked { watch: w, changed: None, problem: String::new() };
    }
    w["changedAt"] = js::num(now);
    Checked { watch: w, changed: Some((part_was, part)), problem: String::new() }
}

/// What the person reads about a change.
fn said(before: &str, now: &str) -> String {
    if before == now {
        // The whole page is watched, and what changed is past the start that is kept.
        return "Something further down the page changed.".into();
    }
    format!("Before: {before}\nNow: {now}")
}

fn hours(cfg: &Value) -> f64 {
    Some(js::number(cfg.pointer("/moreTools/watchHours"))).filter(|h| *h > 0.0).unwrap_or(6.0)
}

/// checkDueWatches: the pages that are due are read again and the list saved; what to say about each that changed.
pub fn check_due(fetch: &dyn Fetch, cfg: &Value, now: f64, stop: &(dyn Fn() -> bool + Sync)) -> Vec<String> {
    let mut out = Vec::new();
    if !self_help::tool_on(cfg, "pageWatch") {
        return out;
    }
    for w in load(cfg) {
        if stop() {
            break;
        }
        if truthy(w.get("checked")) && now - js::number(w.get("checked")) < hours(cfg) * 3_600_000.0 {
            continue;
        }
        let r = check(fetch, &w, now, stop);
        if stop() {
            break;
        }
        let mut kept = false;
        let saved = change(cfg, |all| {
            if let Some(x) = all.iter_mut().find(|x| x["id"] == w["id"]) {
                *x = r.watch.clone();
                kept = true;
            }
            kept
        });
        // Not saved: the next look finds the change again, so it isn't said twice.
        if let (true, Ok(()), Some((before, now))) = (kept, saved, &r.changed) {
            let url = js::string_or_empty(w.get("url"));
            let what = Some(js::string_or_empty(w.get("what"))).filter(|x| !x.is_empty()).unwrap_or(url.clone());
            out.push(format!("{what} changed.\n{}\n{url}", said(before, now)));
        }
    }
    out
}

/// The watch_page tool: { action: add | list | remove | check, url, find, what, id }.
pub fn tool(fetch: &dyn Fetch, cfg: &Value, args: &Value, now: f64, stop: &(dyn Fn() -> bool + Sync)) -> Result<String, String> {
    if !self_help::tool_on(cfg, "pageWatch") {
        return Ok(OFF.into());
    }
    let s = |k: &str| if truthy(args.get(k)) { js::string(args.get(k)) } else { String::new() };
    let list = load(cfg);
    let id = s("id");
    let found = list.iter().find(|w| !id.is_empty() && js::string_or_empty(w.get("id")) == id);
    match s("action").as_str() {
        "add" => {
            let full = || Ok(format!("{MAX_WATCHES} pages are watched already, the most there can be. Remove one first."));
            if list.len() >= MAX_WATCHES {
                return full();
            }
            let u = Url::parse(&s("url")).ok_or("Invalid URL")?;
            let what = Some(js::slice(&s("what"), 80)).filter(|w| !w.is_empty()).unwrap_or_else(|| u.hostname().to_string());
            let id = js::slice(&crate::agent::live::new_uuid(), 6);
            let w = json!({ "id": id, "url": u.href(), "find": js::slice(&s("find"), 80), "what": what, "added": js::num(now) });
            let r = check(fetch, &w, now, stop);
            if !r.problem.is_empty() {
                let hint = if s("find").is_empty() { "" } else { " Try other words from right before the part, as the page writes them." };
                return Ok(format!("It couldn't be watched: {}{hint}", r.problem));
            }
            let part = js::string_or_empty(r.watch.get("part"));
            let mut room = true;
            change(cfg, |all| {
                room = all.len() < MAX_WATCHES;
                if room {
                    all.push(r.watch);
                }
                room
            })?;
            if !room {
                return full();
            }
            let h = hours(cfg);
            Ok(format!("Watching {what} (id {id}), every {} hour{}. It says now: \"{part}\". A reminder pops up when that changes. The user can change how often in Settings, Tools.", js::num_text(h), if h == 1.0 { "" } else { "s" }))
        }
        "remove" => {
            if found.is_none() {
                return Ok("No watched page has that id. Call watch_page with action list.".into());
            }
            change(cfg, |all| {
                all.retain(|w| js::string_or_empty(w.get("id")) != id);
                true
            })?;
            Ok("Stopped watching it.".into())
        }
        "check" => {
            let Some(w) = found else { return Ok("No watched page has that id. Call watch_page with action list.".into()) };
            let r = check(fetch, w, now, stop);
            change(cfg, |all| {
                let mine = all.iter_mut().find(|x| x["id"] == w["id"]);
                let there = mine.is_some();
                if let Some(x) = mine {
                    *x = r.watch.clone();
                }
                there
            })?;
            Ok(match &r.changed {
                _ if !r.problem.is_empty() => format!("Couldn't check it: {}", r.problem),
                Some((before, now)) if before == now => said(before, now),
                Some((before, now)) => format!("It changed. Before: \"{before}\". Now: \"{now}\"."),
                None => format!("No change. It says: \"{}\".", js::string_or_empty(r.watch.get("part"))),
            })
        }
        _ if list.is_empty() => Ok("No pages are being watched.".into()),
        _ => Ok(list
            .iter()
            .map(|w| {
                let s = |k: &str| js::string_or_empty(w.get(k));
                let find = if s("find").is_empty() { String::new() } else { format!(" watching \"{}\"", s("find")) };
                let problem = if s("problem").is_empty() { String::new() } else { format!("; problem: {}", s("problem")) };
                format!("{}: {} ({}){find}; last: \"{}\"{problem}", s("id"), s("what"), s("url"), js::slice(&s("part"), 100))
            })
            .collect::<Vec<_>>()
            .join("\n")),
    }
}

/// The watch_page step's line in the chat.
pub fn summary(args: &Value) -> String {
    let s = |k: &str| if truthy(args.get(k)) { format!(" {}", js::slice(&js::string(args.get(k)), 80)) } else { String::new() };
    let on = if truthy(args.get("url")) { s("url") } else { s("id") };
    format!("watch page:{}{on}", s("action"))
}

/// Starts the look for pages that are due, every 5 minutes (with the chat desk). It ends when the brain stops.
pub fn start_timer(b: &crate::Brain) {
    let twin = b.twin();
    let loops = b.loops.clone();
    b.loops.spawn("page-watch", move || {
        while loops.sleep(LOOK_EVERY) {
            let cfg = twin.cfg();
            for text in check_due(twin.fetch.as_ref(), &cfg, js::now_ms().floor(), &|| loops.quitting()) {
                crate::logbook::log(&cfg, "page watch", text.lines().next().unwrap_or(""));
                let mut ev = json!({ "type": "reminder", "text": text, "watch": true });
                if self_help::tool_on(&cfg, "phoneReminders") {
                    ev["phone"] = json!(true);
                }
                crate::chat_writes::broadcast(&twin, ev);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::Opened;
    use std::sync::Mutex;

    /// Made-up pages by address: (status, headers, body); every address asked is written down.
    #[derive(Default)]
    struct Pages {
        pages: Mutex<std::collections::HashMap<String, (u16, Vec<(String, String)>, String)>>,
        asked: Mutex<Vec<String>>,
    }
    impl Pages {
        fn put(&self, url: &str, body: &str) {
            self.answer(url, 200, &[("content-type", "text/html")], body);
        }
        fn answer(&self, url: &str, status: u16, headers: &[(&str, &str)], body: &str) {
            self.pages.lock().unwrap().insert(url.into(), (status, headers.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), body.into()));
        }
    }
    impl Fetch for Pages {
        fn open(&self, _m: &str, url: &str, _h: &[(String, String)], _c: &Arc<Cut>) -> Result<Opened, String> {
            self.asked.lock().unwrap().push(url.into());
            let (status, headers, body) = self.pages.lock().unwrap().get(url).cloned().ok_or("fetch failed")?;
            Ok(Opened { status, headers, body: Box::new(std::io::Cursor::new(body.into_bytes())) })
        }
    }

    const GO: &(dyn Fn() -> bool + Sync) = &|| false;
    const H: f64 = 3_600_000.0;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(tag: &str) -> (Dir, Value) {
        let d = std::env::temp_dir().join(format!("ls-page-watch-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let cfg = json!({ "dataDir": d, "moreTools": { "pageWatch": true, "watchHours": 6 } });
        (Dir(d), cfg)
    }

    #[test]
    fn a_price_is_watched_and_a_change_is_said_once() {
        let (_d, cfg) = dir("price");
        let p = Pages::default();
        let url = "https://shop.example/deck";
        p.put(url, "<html><script>var Price=1</script><p>Deck</p><b>Price</b> &euro; $10 <i>In stock</i></html>");
        let t = tool(&p, &cfg, &json!({ "action": "add", "url": url, "find": "price", "what": "the deck" }), H, GO).unwrap();
        assert!(t.starts_with("Watching the deck (id ") && t.contains("every 6 hours") && t.contains("\"Price &euro; $10 In stock\""), "{t}");
        let id = load(&cfg)[0]["id"].as_str().unwrap().to_string();
        p.put(url, "<p>Deck</p><b>Price</b> $8");
        assert!(check_due(&p, &cfg, 6.0 * H, GO).is_empty(), "not due yet");
        assert_eq!(check_due(&p, &cfg, 7.0 * H, GO), vec![format!("the deck changed.\nBefore: Price &euro; $10 In stock\nNow: Price $8\n{url}")]);
        assert!(check_due(&p, &cfg, 13.0 * H, GO).is_empty());
        assert_eq!(tool(&p, &cfg, &json!({ "action": "check", "id": id }), 14.0 * H, GO).unwrap(), "No change. It says: \"Price $8\".");
        p.put(url, "Sold out");
        assert_eq!(tool(&p, &cfg, &json!({ "action": "check", "id": id }), 15.0 * H, GO).unwrap(), "Couldn't check it: \"price\" isn't on the page.");
        assert_eq!(tool(&p, &cfg, &json!({ "action": "list" }), 15.0 * H, GO).unwrap(), format!("{id}: the deck ({url}) watching \"price\"; last: \"Price $8\"; problem: \"price\" isn't on the page now"));
        assert_eq!(tool(&p, &cfg, &json!({ "action": "remove" }), 15.0 * H, GO).unwrap(), "No watched page has that id. Call watch_page with action list.");
        assert_eq!(tool(&p, &cfg, &json!({ "action": "remove", "id": id }), 15.0 * H, GO).unwrap(), "Stopped watching it.");
        assert_eq!(tool(&p, &cfg, &json!({ "action": "list" }), 15.0 * H, GO).unwrap(), "No pages are being watched.");
        let off = json!({ "dataDir": cfg["dataDir"], "moreTools": { "pageWatch": false } });
        assert_eq!(tool(&p, &off, &json!({ "action": "list" }), H, GO).unwrap(), OFF);
    }

    #[test]
    fn a_whole_page_is_compared_to_its_end() {
        let p = Pages::default();
        let url = "https://news.example/";
        let long = "word ".repeat(200);
        p.put(url, &long);
        let r = check(&p, &json!({ "url": url }), 1.0, GO);
        assert!(r.changed.is_none() && r.watch["whole"].as_str().unwrap().len() == 64);
        p.put(url, &format!("{long} new"));
        let r = check(&p, &r.watch, 2.0, GO);
        let (a, b) = r.changed.unwrap();
        assert_eq!(said(&a, &b), "Something further down the page changed.");
        assert_eq!(r.watch["changedAt"], 2);
    }

    #[test]
    fn home_network_addresses_and_files_are_refused_on_every_hop() {
        let p = Pages::default();
        p.answer("https://a.example/", 302, &[("location", "/b")], "");
        p.answer("https://a.example/b", 301, &[("location", "http://192.168.1.1/admin")], "");
        assert_eq!(read_page(&p, "https://a.example/", GO).unwrap_err(), "Addresses on the home network aren't watched.");
        assert_eq!(*p.asked.lock().unwrap(), vec!["https://a.example/", "https://a.example/b"]);
        assert_eq!(read_page(&p, "http://localhost:8080/", GO).unwrap_err(), "Addresses on the home network aren't watched.");
        assert_eq!(read_page(&p, "file:///etc/passwd", GO).unwrap_err(), "Only http and https pages can be watched.");
        p.answer("https://loop.example/", 302, &[("location", "https://loop.example/")], "");
        assert_eq!(read_page(&p, "https://loop.example/", GO).unwrap_err(), "That page redirects too many times.");
        p.answer("https://a.example/x.zip", 200, &[("content-type", "application/zip")], "PK");
        assert_eq!(read_page(&p, "https://a.example/x.zip", GO).unwrap_err(), "That link is a application/zip, not a page.");
        p.answer("https://a.example/gone", 404, &[], "");
        assert_eq!(read_page(&p, "https://a.example/gone", GO).unwrap_err(), "The page answered 404.");
        assert_eq!(read_page(&p, "not an address", GO).unwrap_err(), "Invalid URL");
    }

    #[test]
    fn a_page_removed_while_it_is_read_stays_removed_and_the_list_holds_twenty() {
        let (_d, cfg) = dir("list");
        struct Removes(Pages, Value);
        impl Fetch for Removes {
            fn open(&self, m: &str, url: &str, h: &[(String, String)], c: &Arc<Cut>) -> Result<Opened, String> {
                change(&self.1, |l| {
                    l.clear();
                    true
                })
                .unwrap();
                self.0.open(m, url, h, c)
            }
        }
        let p = Pages::default();
        p.put("https://a.example/", "new");
        change(&cfg, |l| {
            l.push(json!({ "id": "x", "url": "https://a.example/", "part": "old", "whole": "old" }));
            true
        })
        .unwrap();
        let p = Removes(p, cfg.clone());
        assert!(check_due(&p, &cfg, H, GO).is_empty());
        assert!(load(&cfg).is_empty());
        change(&cfg, |l| {
            l.extend((0..MAX_WATCHES).map(|i| json!({ "id": i })));
            true
        })
        .unwrap();
        assert!(tool(&p.0, &cfg, &json!({ "action": "add", "url": "https://a.example/" }), H, GO).unwrap().starts_with("20 pages are watched already"));
    }

    #[test]
    fn the_part_is_found_in_any_case() {
        assert_eq!(part_of("İstanbul  Latest\nRELEASE v2", "latest release").unwrap().0, "Latest RELEASE v2");
        assert!(part_of("nothing", "price").is_none());
        assert_eq!(summary(&json!({ "action": "add", "url": "https://a.example" })), "watch page: add https://a.example");
        assert_eq!(summary(&json!({ "action": "remove", "id": "ab12" })), "watch page: remove ab12");
    }
}
