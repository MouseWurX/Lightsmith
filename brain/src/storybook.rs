// A saved Adventure campaign as files (adventure.js adventureRoute): the storybook, one HTML page with the story and
// its scene pictures inside it (GET /api/adventure/storybook/<id>, and .../<id>/save to download a copy), and the
// campaign file sent to a friend's Bob (GET /api/adventure/export/<id>, adventure-table.js packCampaign).
//
// Cut-over: Node shows the game at the table (its memory) when its id is asked for; Rust reads the saved campaign
// (adventures/<id>.json), which is what Node shows for every game not at the table.

use crate::everyday::date_parse;
use crate::js;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const PICS_MAX: usize = 12 * 1024 * 1024;

fn games_dir(cfg: &Value) -> PathBuf {
    let d = js::string_or_empty(cfg.get("dataDir"));
    Path::new(if d.is_empty() { "." } else { &d }).join("adventures")
}

fn id_ok(id: &str) -> bool {
    (4..=40).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// adventure.js loadGame: a saved campaign by id, read with JSON.parse (a byte-order mark makes it missing).
pub fn load_game(cfg: &Value, id: &str) -> Option<Value> {
    if !id_ok(id) {
        return None;
    }
    js::read_json_strict(&games_dir(cfg).join(format!("{id}.json")))
}

/// adventure.js h: text made safe for HTML.
fn h(v: Option<&Value>) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    esc(&s)
}
fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

/// String(x || ''), as Bob writes it in a template.
fn or_empty(v: Option<&Value>) -> String {
    if js::truthy(v) {
        js::string(v)
    } else {
        String::new()
    }
}

/// adventure.js para: the game master's words as paragraphs, **bold** and *slanted* kept.
fn para(t: Option<&Value>) -> String {
    use std::sync::OnceLock;
    static BOLD: OnceLock<regex::Regex> = OnceLock::new();
    static EM: OnceLock<regex::Regex> = OnceLock::new();
    static GAP: OnceLock<regex::Regex> = OnceLock::new();
    // JavaScript's `.` stops at every line end, not only \n.
    let bold = BOLD.get_or_init(|| regex::Regex::new(r"\*\*([^\n\r  ]+?)\*\*").unwrap());
    let em = EM.get_or_init(|| regex::Regex::new(r"(^|[^*])\*([^*\n]+)\*").unwrap());
    let gap = GAP.get_or_init(|| regex::Regex::new(r"\n{2,}").unwrap());
    let text = or_empty(t);
    gap.split(&text)
        .map(js::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            let x = esc(p);
            let x = bold.replace_all(&x, "<strong>$1</strong>");
            let x = em.replace_all(&x, "$1<em>$2</em>");
            format!("<p>{}</p>", x.replace('\n', "<br>"))
        })
        .collect()
}

/// adventure.js picData: a picture from Bob's painter put inside the page (a data: address), or "" for anything else,
/// a picture over 4 MB or one that can't be read.
fn pic_data(cfg: &Value, url: &str) -> String {
    let Some(name) = url.strip_prefix("/images/").filter(|n| !n.is_empty() && !n.contains(['/', '?', '#'])) else { return String::new() };
    let painter = js::string_or_empty(cfg.get("painterDir"));
    if painter.is_empty() {
        return String::new();
    }
    let Some(name) = decode_uri_component(name) else { return String::new() };
    let base = name.rsplit(if cfg!(windows) { &['/', '\\'][..] } else { &['/'][..] }).next().unwrap_or("").to_string();
    let f = Path::new(&painter).join(&base);
    let ext = base.rfind('.').filter(|i| *i > 0).map(|i| base[i..].to_lowercase()).unwrap_or_default();
    let ty = match ext.as_str() {
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".webp" => "image/webp",
        _ => return String::new(),
    };
    match std::fs::metadata(&f) {
        Ok(m) if m.len() <= 4 * 1024 * 1024 => {}
        _ => return String::new(),
    }
    match std::fs::read(&f) {
        Ok(b) => format!("data:{ty};base64,{}", base64(&b)),
        Err(_) => String::new(),
    }
}

/// decodeURIComponent, or None where Node throws.
fn decode_uri_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(s.get(i + 1..i + 3).and_then(|x| u8::from_str_radix(x, 16).ok())?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { A[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// `(a.at || 0) <= (b.at || 0)` as JavaScript compares: two texts by their characters, anything else as numbers.
fn at_le(a: Option<&Value>, b: Option<&Value>) -> bool {
    let pick = |v: Option<&Value>| if js::truthy(v) { v.cloned().unwrap() } else { json!(0) };
    match (pick(a), pick(b)) {
        (Value::String(x), Value::String(y)) => x.encode_utf16().cmp(y.encode_utf16()) != std::cmp::Ordering::Greater,
        (x, y) => js::number(Some(&x)) <= js::number(Some(&y)),
    }
}

/// A list the way `for (const x of v || [])` walks it; Err is Node's TypeError for something that can't be walked.
/// Entries that are null, or a list that isn't one, are not ported (Node's errors for them differ by place).
fn walk<'a>(v: Option<&'a Value>, what: &str) -> Result<Vec<&'a Value>, String> {
    match v {
        Some(Value::Array(a)) if a.iter().all(|x| !x.is_null()) => Ok(a.iter().collect()),
        x if !js::truthy(x) => Ok(vec![]),
        _ => Err(format!("not ported yet: {what} saved in a shape Bob doesn't write")),
    }
}

/// adventure.js storybookHtml.
pub fn storybook_html(cfg: &Value, m: &crate::Machine, g: &Value, save: &str, now_ms: f64) -> Result<String, String> {
    let mut used = 0usize;
    let mut img = |url: Option<&Value>, alt: Option<&Value>| -> String {
        if !js::truthy(url) {
            return String::new();
        }
        let src = pic_data(cfg, &or_empty(url));
        if src.is_empty() || used + src.len() > PICS_MAX {
            return String::new();
        }
        used += src.len();
        format!("<figure><img src=\"{}\" alt=\"{}\"></figure>", esc(&src), h(alt))
    };
    // [...(g.scenes || [])]: a number, true or an object can't be spread (Node's TypeError, a 409).
    if matches!(g.get("scenes"), Some(Value::Object(_) | Value::Number(_) | Value::Bool(true))) {
        return Err("(g.scenes || []) is not iterable".into());
    }
    let mut scenes: std::collections::VecDeque<&Value> = walk(g.get("scenes"), "g.scenes")?.into_iter().collect();
    let key = |k: Option<&Value>| match k.and_then(Value::as_str) {
        Some("fight") => "fight",
        Some("talk") => "talk",
        _ => "place",
    };
    let prop = |k: &str| g.get("props").filter(|p| p.is_object()).and_then(|p| p.get(k)).cloned();
    let mut parts: Vec<String> = vec![];
    for l in walk(g.get("log"), "g.log")? {
        while let Some(sc) = scenes.front() {
            if !at_le(sc.get("at"), l.get("at")) {
                break;
            }
            let sc = scenes.pop_front().unwrap();
            let pic = if js::truthy(sc.get("pic")) { sc.get("pic").cloned() } else { prop(&format!("picture:{}", key(sc.get("kind")))) };
            parts.push(format!("<h2>Scene {}: {}</h2>{}", js::string(sc.get("n")), h(sc.get("title")), img(pic.as_ref(), sc.get("title"))));
        }
        let who = l.get("who").and_then(Value::as_str).unwrap_or("");
        if who == "gm" {
            parts.push(format!("<div class=\"gm\">{}</div>", para(l.get("text"))));
        } else if who == "you" || who == "player" {
            let text = or_empty(l.get("text"));
            let text = text.strip_prefix("💬 ").unwrap_or(&text);
            let dice = if js::truthy(l.get("dice")) { format!(" <span class=\"dice\">🎲 {}</span>", h(l.get("dice"))) } else { String::new() };
            parts.push(format!("<p class=\"turn\"><strong>{}</strong>: {}{dice}</p>", h(l.get("name")), esc(text)));
        } else if who == "app" && js::truthy(l.get("reward")) {
            parts.push(format!("<p class=\"reward\">{}</p>", h(l.get("text"))));
        }
    }
    for sc in scenes {
        parts.push(format!("<h2>Scene {}: {}</h2>{}", js::string(sc.get("n")), h(sc.get("title")), img(sc.get("pic"), sc.get("title"))));
    }
    let mut party = String::new();
    for c in walk(g.get("party"), "g.party")? {
        let who = match c.get("who").and_then(Value::as_str) {
            Some("you") => " (you)",
            Some("friend") => " (a friend)",
            _ => "",
        };
        let gains = match c.get("gains") {
            Some(Value::Array(a)) if !a.is_empty() => format!(". Earned: {}", esc(&a.iter().map(|x| if x.is_null() { String::new() } else { js::string(Some(x)) }).collect::<Vec<_>>().join(", "))),
            Some(Value::String(s)) if !s.is_empty() => return Err("c.gains.join is not a function".into()),
            _ => String::new(),
        };
        let out = if js::truthy(c.get("out")) { ". Went out in style" } else { "" };
        party.push_str(&format!("<li><strong>{}</strong>, {}{who}. {}{gains}{out}</li>", h(c.get("name")), h(c.get("className")), h(c.get("trait"))));
    }
    let mut quests = String::new();
    for q in walk(g.get("quests"), "g.quests")? {
        quests.push_str(&format!("<li>{} {}</li>", if js::truthy(q.get("done")) { "☑" } else { "☐" }, h(q.get("text"))));
    }
    // new Date(g.started || g.at || Date.now()).toISOString().slice(0, 10)
    let when_v = [g.get("started"), g.get("at")].into_iter().find(|v| js::truthy(*v)).flatten();
    let ms = match when_v {
        None => now_ms,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => date_parse(m, s),
        Some(Value::Bool(true)) => 1.0,
        Some(_) => return Err("not ported yet: a start time that isn't a number or text".into()),
    };
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        return Err("Invalid time value".into());
    }
    let when = js::slice(&js::iso_time(ms.trunc()), 10);
    let n_scenes = match g.get("scenes") {
        Some(Value::Array(a)) => a.len(),
        _ => 0,
    };
    let first_has_pic = matches!(g.get("scenes"), Some(Value::Array(a)) if a.first().is_some_and(|s| js::truthy(s.get("pic"))));
    let top = match prop("picture:place") {
        Some(p) if js::truthy(Some(&p)) && !first_has_pic => img(Some(&p), g.get("title")),
        _ => String::new(),
    };
    let nav = if save.is_empty() { String::new() } else { format!("<nav><a href=\"{}\">💾 Save a copy</a></nav>", esc(save)) };
    let quests = if quests.is_empty() { String::new() } else { format!("<h2>The quest log</h2><ul>{quests}</ul>") };
    let end = if g.get("status").and_then(Value::as_str) == Some("over") { "The end." } else { "To be continued…" };
    Ok(format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{title}</title>
<style>:root{{--bg:#fbf7ef;--ink:#2b2620;--soft:#6b6155;--line:#e2d8c6}}@media (prefers-color-scheme:dark){{:root{{--bg:#1d1a16;--ink:#ece4d6;--soft:#a99d8c;--line:#3a332a}}}}
body{{background:var(--bg);color:var(--ink);font:18px/1.6 Georgia,'Times New Roman',serif;margin:0;padding:24px 16px}}main{{max-width:720px;margin:0 auto}}
h1{{font-size:2em;margin:.2em 0}}h2{{margin-top:2em;border-top:1px solid var(--line);padding-top:1em}}.sub,.turn .dice,.end{{color:var(--soft)}}.turn{{font-style:italic}}.dice{{font-style:normal;font-size:.85em}}
.reward{{font-weight:bold}}figure{{margin:1em 0}}img{{max-width:100%;border-radius:8px}}nav{{margin-bottom:1em;font-family:system-ui,sans-serif}}nav a{{color:inherit}}@media print{{nav{{display:none}}}}</style></head>
<body><main>{nav}
<h1>{title}</h1><p class=\"sub\">{setting} · {when} · {n_scenes} scene{s}</p>
{top}
<h2>The party</h2><ul>{party}</ul>
{parts}
{quests}
<p class=\"end\">{end} Told by Bob, the game master.</p></main></body></html>",
        title = h(g.get("title")),
        setting = h(g.get("settingText")),
        s = if n_scenes == 1 { "" } else { "s" },
        parts = parts.join("\n"),
    ))
}

/// The file name a campaign's title gives: `[^\w .-]+` taken out, trimmed, cut to `max` characters first or after.
fn safe_name(title: &str) -> String {
    title.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ' ' | '.' | '-')).collect::<String>()
}

/// GET /api/adventure/storybook/<id> (to read) and /api/adventure/storybook/<id>/save (a copy to download).
pub fn get_storybook(b: &Brain, c: &Call) -> Reply {
    let rest = c.path.strip_prefix("/api/adventure/storybook/").unwrap_or("");
    let (id, save) = match rest.strip_suffix("/save") {
        Some(id) => (id, true),
        None => (rest, false),
    };
    if !id_ok(id) {
        return Reply::err(404, "no");
    }
    let cfg = b.cfg();
    let Some(g) = load_game(&cfg, id) else { return Reply::err(404, "I can't find that campaign.") };
    let link = if save { String::new() } else { format!("/api/adventure/storybook/{id}/save") };
    let html = match storybook_html(&cfg, &b.machine, &g, &link, js::now_ms()) {
        Ok(h) => h,
        Err(e) if e.starts_with("not ported yet") => return Reply::err(501, &e),
        Err(e) => return Reply::err(409, &e),
    };
    let title = or_empty(g.get("title"));
    let name = js::slice(js::trim(&safe_name(if title.is_empty() { "storybook" } else { &title })), 60);
    let name = format!("{}.html", if name.is_empty() { "storybook" } else { &name });
    let mut head = vec![("cache-control", "no-store"), ("content-security-policy", "default-src 'none'; img-src data:; style-src 'unsafe-inline'")];
    let disp = format!("attachment; filename=\"{name}\"");
    if save {
        head.push(("content-disposition", &disp));
    }
    Reply::bytes_with_head(200, "text/html; charset=utf-8", html.into_bytes(), &head)
}

/// adventure-table.js packCampaign: the campaign as a friend's Bob takes it in, without its pictures, secrets and
/// Bob-Net addresses. `made` is the time now.
pub fn pack_campaign(g: &Value, now_ms: f64) -> Result<Value, String> {
    let Some(o) = g.as_object() else { return Err("not ported yet: a campaign that isn't an object".into()) };
    let mut rest: Map<String, Value> = o.clone();
    for k in ["props", "secrets", "tell", "riddle"] {
        rest.shift_remove(k);
    }
    let party: Vec<Value> = walk(g.get("party"), "g.party")?
        .into_iter()
        .map(|c| {
            let mut c = js::spread(Some(c));
            c.shift_remove("address");
            c.shift_remove("rerollUsed");
            let who = match c.get("who") {
                Some(Value::String(w)) if w == "net" => json!("bob"),
                Some(w) => w.clone(),
                None => Value::Null,
            };
            if who.is_null() && !c.contains_key("who") {
                // { ...c, who: c.who } adds who (undefined), which JSON leaves out.
            } else {
                c.insert("who".into(), who);
            }
            Value::Object(c)
        })
        .collect();
    let scenes: Vec<Value> = walk(g.get("scenes"), "g.scenes")?
        .into_iter()
        .map(|s| {
            let mut s = js::spread(Some(s));
            s.shift_remove("pic");
            Value::Object(s)
        })
        .collect();
    rest.insert("party".into(), json!(party));
    rest.insert("scenes".into(), json!(scenes));
    rest.insert("props".into(), json!({}));
    let status = match g.get("status") {
        Some(Value::String(s)) if s == "playing" => json!("paused"),
        Some(v) => v.clone(),
        None => Value::Null,
    };
    if !status.is_null() || g.get("status").is_some() {
        rest.insert("status".into(), status);
    }
    Ok(json!({ "kind": "bob-adventure", "version": 1, "made": js::iso_time(now_ms), "game": rest }))
}

/// GET /api/adventure/export/<id>: the campaign as one file to send to a friend's Bob.
pub fn get_export(b: &Brain, c: &Call) -> Reply {
    let id = c.path.strip_prefix("/api/adventure/export/").unwrap_or("");
    if !id_ok(id) {
        return Reply::err(404, "no");
    }
    let cfg = b.cfg();
    let Some(g) = load_game(&cfg, id) else { return Reply::err(404, "I can't find that campaign.") };
    let packed = match pack_campaign(&g, js::now_ms()) {
        Ok(p) => p,
        Err(e) if e.starts_with("not ported yet") => return Reply::err(501, &e),
        Err(e) => return Reply::err(409, &e),
    };
    // campaignFileName: clip(title, 60) (spaces squeezed, trimmed, cut), then [^\w .-]+ out and trimmed again.
    let title = js::slice(js::trim(&js::squash_space(&or_empty(g.get("title")))), 60);
    let title = if title.is_empty() { "campaign".to_string() } else { title };
    let name = js::trim(&safe_name(&title)).to_string();
    let name = format!("{}.bobadventure.json", if name.is_empty() { "campaign" } else { &name });
    let disp = format!("attachment; filename=\"{name}\"");
    Reply::bytes_with_head(200, "application/json; charset=utf-8", packed.to_string().into_bytes(), &[("cache-control", "no-store"), ("content-disposition", &disp)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraphs_keep_bold_and_slanted_words_as_bob_writes_them() {
        assert_eq!(para(Some(&json!("A **big** *door*.\n\n  Then <you>.\nGo"))), "<p>A <strong>big</strong> <em>door</em>.</p><p>Then &lt;you&gt;.<br>Go</p>");
        assert_eq!(para(Some(&json!(null))), "");
    }

    #[test]
    fn names_lose_what_a_file_name_cant_hold() {
        assert_eq!(safe_name("The Inn: \"Part 2\" / é"), "The Inn Part 2  ");
        assert_eq!(base64(b"ab"), "YWI=");
    }
}
