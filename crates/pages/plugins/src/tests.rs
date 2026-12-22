// The plugin system end to end against a fake catalog and a fake home folder in the test's own temporary space.
// No network, no real brain (the brain client points at a port nothing listens on and is never called).
use super::*;
use lightsmith_shell::{Brain, Ctx, Reply};
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::sync::Mutex;

/// Files by address. `calls` counts fetches so tests can see nothing was fetched.
#[derive(Default)]
struct Fake {
    files: Mutex<HashMap<String, Vec<u8>>>,
    calls: Mutex<u32>,
}

impl Fake {
    fn put(&self, url: &str, b: impl Into<Vec<u8>>) { self.files.lock().unwrap().insert(url.into(), b.into()); }
}

impl Fetch for Fake {
    fn get(&self, url: &str, max: u64) -> Result<Vec<u8>, String> {
        *self.calls.lock().unwrap() += 1;
        let b = self.files.lock().unwrap().get(url).cloned().ok_or(format!("404 {url}"))?;
        if b.len() as u64 > max { return Err("too big".into()); }
        Ok(b)
    }
}

const CAT: &str = "https://catalog.invalid/catalog.json";

struct Rig {
    home: PathBuf,
    fake: Arc<Fake>,
    page: PluginsPage,
    cx: Ctx,
    rx: Receiver<Reply>,
}

impl Drop for Rig {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.home); }
}

fn rig(name: &str) -> Rig {
    let home = std::env::temp_dir().join(format!("lightsmith-plugins-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let fake = Arc::new(Fake::default());
    let page = PluginsPage::with(Some(home.clone()), CAT.into(), fake.clone());
    let (cx, rx) = Ctx::new(Brain::new(9), || {});
    Rig { home, fake, page, cx, rx }
}

impl Rig {
    /// Waits for the background call and hands it to the page, as the window does.
    fn settle(&mut self) {
        let r = self.rx.recv_timeout(std::time::Duration::from_secs(10)).expect("a reply");
        self.page.on_reply(r, &mut self.cx);
    }
    fn added(&mut self) -> Vec<&'static str> { self.cx.add_pages.drain(..).map(|p| p.id()).collect() }
    fn removed(&mut self) -> Vec<String> { self.cx.remove_pages.drain(..).collect() }

    /// Publishes a plugin in the fake catalog; returns its catalog entry.
    fn publish(&self, id: &str, version: &str, files: &[(&str, String)], extra: Value) -> Value {
        let mut list = Vec::new();
        for (path, body) in files {
            let url = format!("https://files.invalid/{id}/{version}/{path}");
            self.fake.put(&url, body.clone());
            list.push(json!({ "path": path, "url": url, "sha256": store::sha256_hex(body.as_bytes()), "size": body.len() }));
        }
        let mut e = json!({ "id": id, "name": id.to_uppercase(), "version": version, "permissions": ["brain"], "files": list });
        if let Value::Object(x) = extra { for (k, v) in x { e[k] = v; } }
        e
    }
    fn catalog(&mut self, entries: Vec<Value>) {
        self.fake.put(CAT, json!({ "version": 1, "plugins": entries }).to_string());
        self.page.check_catalog(&mut self.cx);
        self.settle();
    }
}

fn manifest(id: &str, version: &str) -> String {
    json!({ "id": id, "name": id.to_uppercase(), "version": version, "permissions": ["brain"], "pages": ["pages/main.json"] }).to_string()
}
fn page_file(id: &str, view: &str) -> String {
    json!({ "id": id, "title": "Games", "icon": "gamepad", "view": view }).to_string()
}
fn simple(r: &Rig, id: &str, version: &str) -> Value {
    r.publish(id, version, &[("plugin.json", manifest(id, version)), ("pages/main.json", page_file(id, "games"))], json!({}))
}

#[test]
fn plugins_are_invisible_until_installed_and_nothing_is_fetched_at_start() {
    let mut r = rig("invisible");
    r.page.start(&mut r.cx);
    assert!(r.added().is_empty());
    assert_eq!(*r.fake.calls.lock().unwrap(), 0, "no network call at start");
    let e = simple(&r, "games", "1.0.0");
    r.catalog(vec![e]);
    assert_eq!(r.page.catalog().unwrap().len(), 1);
    assert!(r.added().is_empty(), "a catalog entry adds no page");
}

#[test]
fn install_shows_the_page_and_remove_takes_it_out_cleanly() {
    let mut r = rig("install");
    r.page.start(&mut r.cx);
    let e = simple(&r, "games", "1.0.0");
    r.catalog(vec![e]);
    r.page.install("games", &mut r.cx);
    assert!(r.page.is_busy("games"));
    r.settle();
    assert_eq!(r.page.note().unwrap().0, Status::Ok, "{:?}", r.page.note());
    assert_eq!(r.added(), vec!["games"]);
    assert!(r.home.join("plugins/games/pages/main.json").is_file());
    assert_eq!(r.page.installed().len(), 1);

    // A fresh window finds it at start.
    let mut again = PluginsPage::with(Some(r.home.clone()), CAT.into(), r.fake.clone());
    let (mut cx2, _rx2) = Ctx::new(Brain::new(9), || {});
    again.start(&mut cx2);
    assert_eq!(cx2.add_pages.iter().map(|p| p.id()).collect::<Vec<_>>(), vec!["games"]);

    r.page.remove("games", &mut r.cx);
    assert_eq!(r.removed(), vec!["games"], "pages leave before the folder goes");
    r.settle();
    assert!(!r.home.join("plugins/games").exists());
    let left: Vec<_> = std::fs::read_dir(r.home.join("plugins")).unwrap().flatten().collect();
    assert!(left.is_empty(), "nothing left behind: {left:?}");
    assert!(r.page.installed().is_empty());
    assert!(r.added().is_empty() && r.removed().is_empty());
}

#[test]
fn update_replaces_the_plugin_and_refreshes_its_pages() {
    let mut r = rig("update");
    r.page.start(&mut r.cx);
    let e = simple(&r, "games", "1.0.0");
    r.catalog(vec![e]);
    r.page.install("games", &mut r.cx);
    r.settle();
    r.added();
    std::fs::write(r.home.join("plugins/games/stale.txt"), "old").unwrap();
    let e2 = simple(&r, "games", "1.1.0");
    r.catalog(vec![e2]);
    r.page.install("games", &mut r.cx);
    r.settle();
    assert!(r.page.note().unwrap().1.contains("updated to 1.1.0"), "{:?}", r.page.note());
    assert_eq!(r.removed(), vec!["games"]);
    assert_eq!(r.added(), vec!["games"]);
    assert!(!r.home.join("plugins/games/stale.txt").exists(), "an update is a clean copy");
    assert_eq!(r.page.installed()[0].manifest.as_ref().unwrap().version, "1.1.0");
}

#[test]
fn a_bad_download_installs_nothing_and_keeps_the_old_copy() {
    let mut r = rig("bad");
    r.page.start(&mut r.cx);
    let good = simple(&r, "games", "1.0.0");
    r.catalog(vec![good]);
    r.page.install("games", &mut r.cx);
    r.settle();
    r.added();
    // 1.1.0 whose page file was changed after the catalog was made.
    let e = simple(&r, "games", "1.1.0");
    r.fake.put("https://files.invalid/games/1.1.0/pages/main.json", page_file("games", "gamex"));
    r.catalog(vec![e]);
    r.page.install("games", &mut r.cx);
    r.settle();
    assert_eq!(r.page.note().unwrap().0, Status::Bad);
    assert!(r.page.note().unwrap().1.contains("checksum"), "{:?}", r.page.note());
    assert_eq!(r.page.installed()[0].manifest.as_ref().unwrap().version, "1.0.0");
    let names: Vec<String> = std::fs::read_dir(r.home.join("plugins")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["games"], "no staging folder left");
    assert!(r.added().is_empty() && r.removed().is_empty());
}

#[test]
fn the_manifest_must_agree_with_the_catalog() {
    let r = rig("agree");
    let st = Store::new(&r.home);
    let cat = |e: Value| rules::parse_catalog(&json!({ "version": 1, "plugins": [e] }).to_string()).unwrap().0.remove(0);
    // asks for more than the catalog shows
    let m = json!({ "id": "games", "name": "G", "version": "1.0.0", "permissions": ["brain", "network"], "pages": [] }).to_string();
    let e = cat(r.publish("games", "1.0.0", &[("plugin.json", m)], json!({})));
    assert!(st.install(&e, r.fake.as_ref()).unwrap_err().contains("network"));
    // a different version
    let e = cat(r.publish("games", "2.0.0", &[("plugin.json", manifest("games", "1.0.0")), ("pages/main.json", page_file("games", "games"))], json!({})));
    assert!(st.install(&e, r.fake.as_ref()).unwrap_err().contains("version"));
    // a page it names isn't among the files
    let e = cat(r.publish("games", "1.0.0", &[("plugin.json", manifest("games", "1.0.0"))], json!({})));
    assert!(st.install(&e, r.fake.as_ref()).unwrap_err().contains("pages/main.json"));
    // another plugin's id inside
    let e = cat(r.publish("games", "1.0.0", &[("plugin.json", manifest("journey", "1.0.0"))], json!({})));
    assert!(st.install(&e, r.fake.as_ref()).is_err());
    // for another system
    let other = if rules::this_platform() == "windows" { "linux" } else { "windows" };
    let e = cat(r.publish("games", "1.0.0", &[("plugin.json", manifest("games", "1.0.0")), ("pages/main.json", page_file("games", "games"))], json!({ "platforms": [other] })));
    assert!(st.install(&e, r.fake.as_ref()).unwrap_err().contains("works only on"));
    assert!(!r.home.join("plugins/games").exists());
}

#[test]
fn page_files_are_checked_and_an_unknown_view_still_shows_a_page() {
    let r = rig("pages");
    let m = rules::parse_manifest(&manifest("games", "1.0.0"), "games").unwrap();
    let d = Path::new(&r.home);
    let p = |v: Value| spec::parse(&m, d, &v.to_string());
    assert!(p(json!({ "id": "games", "title": "Games", "icon": "gamepad", "view": "games" })).is_ok());
    assert!(p(json!({ "id": "games-scores", "title": "Scores", "icon": "gamepad", "view": "games" })).is_ok());
    assert_eq!(p(json!({ "id": "games", "title": "Games", "icon": "no-such", "view": "games" })).unwrap().icon, "puzzle");
    for bad in [json!({ "id": "chat", "title": "x", "icon": "x", "view": "games" }), json!({ "id": "gamesx", "title": "x", "icon": "x", "view": "games" }),
                json!({ "id": "games-", "title": "x", "icon": "x", "view": "games" }), json!({ "id": "games", "title": "", "icon": "x", "view": "games" }),
                json!({ "id": "games", "title": "x".repeat(25), "icon": "x", "view": "games" }), json!({ "id": "games", "title": "x", "icon": "x", "view": "games", "script": "x" })] {
        assert!(p(bad.clone()).is_err(), "{bad}");
    }
    let s = p(json!({ "id": "games", "title": "Games", "icon": "gamepad", "view": "hologram" })).unwrap();
    let page = views::make(s);
    assert_eq!((page.id(), page.title(), page.removable()), ("games", "Games", true));
    assert!(std::ptr::eq(spec::intern("games"), spec::intern("games")));
}

#[test]
fn two_plugins_cant_share_a_page_id() {
    let mut r = rig("clash");
    r.page.start(&mut r.cx);
    let a = r.publish("ab", "1.0.0", &[("plugin.json", json!({ "id": "ab", "name": "AB", "version": "1.0.0", "permissions": [], "pages": ["p.json"] }).to_string()),
        ("p.json", page_file("ab-cd", "games"))], json!({ "permissions": [] }));
    let b = r.publish("ab-cd", "1.0.0", &[("plugin.json", json!({ "id": "ab-cd", "name": "ABCD", "version": "1.0.0", "permissions": [], "pages": ["p.json"] }).to_string()),
        ("p.json", page_file("ab-cd", "games"))], json!({ "permissions": [] }));
    r.catalog(vec![a, b]);
    r.page.install("ab", &mut r.cx);
    r.settle();
    r.page.install("ab-cd", &mut r.cx);
    r.settle();
    let mut all = r.added();
    all.sort();
    assert_eq!(all, vec!["ab-cd"], "only one page with that id");
}

#[test]
fn tidy_puts_back_a_half_swapped_plugin_and_clears_leftovers() {
    let r = rig("tidy");
    let st = Store::new(&r.home);
    std::fs::create_dir_all(st.dir.join(".old-games-123")).unwrap();
    std::fs::write(st.dir.join(".old-games-123/plugin.json"), manifest("games", "1.0.0")).unwrap();
    std::fs::create_dir_all(st.dir.join(".staging-games-9")).unwrap();
    std::fs::create_dir_all(st.dir.join(".trash-journey-9")).unwrap();
    st.tidy();
    let mut names: Vec<String> = std::fs::read_dir(&st.dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, vec!["games"]);
    assert!(st.remove("..").is_err() && st.remove(".old-x").is_err() && st.remove("a/b").is_err() && st.remove("nothing").is_err());
}

#[test]
fn home_and_catalog_come_from_the_given_environment() {
    let env = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string());
    assert_eq!(store::home(&env(&[("LIGHTSMITH_HOME", "h1"), ("BOB_AGENT_DIR", "h2")])), Some(PathBuf::from("h1")));
    assert_eq!(store::home(&env(&[("BOB_AGENT_DIR", "h2")])), Some(PathBuf::from("h2")));
    assert_eq!(store::home(&env(&[])), None);
    assert_eq!(store::catalog_url(&env(&[])), store::DEFAULT_CATALOG);
    assert_eq!(store::catalog_url(&env(&[("LIGHTSMITH_PLUGIN_CATALOG", "c.json")])), "c.json");
}

/// The catalog shipped in this repository must match its files byte for byte (run
/// `cargo run -p lightsmith-page-plugins --bin lightsmith-make-catalog` after changing a plugin).
#[test]
fn the_shipped_catalog_matches_its_files() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("catalog");
    let raw = std::fs::read_to_string(root.join("catalog.json")).unwrap().replace("\r\n", "\n");
    let (entries, problems) = rules::parse_catalog(&raw).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, vec!["games", "adventure", "journey", "star-citizen", "game-macros", "everyday", "email-automations", "calendar-automations", "office-automations", "file-automations", "web-automations"]);
    for e in &entries {
        for f in &e.files {
            let b = std::fs::read(root.join(&e.id).join(&f.path)).unwrap();
            assert_eq!((b.len() as u64, store::sha256_hex(&b)), (f.size, f.sha256.clone()), "{}/{} is out of date; run lightsmith-make-catalog", e.id, f.path);
            assert!(f.url == format!("https://raw.githubusercontent.com/MouseWurX/Lightsmith-plugins/HEAD/{}/{}", e.id, f.path), "{}", f.url);
        }
        // Each plugin installs and every page file reads.
        let dir = root.join(&e.id);
        let m = rules::parse_manifest(&std::fs::read_to_string(dir.join("plugin.json")).unwrap(), &e.id).unwrap();
        assert_eq!(m.version, e.version);
        for p in &m.pages {
            let s = spec::read(&m, &dir, p).unwrap();
            assert!(views::KNOWN.contains(&s.view.as_str()), "{}", s.view);
            assert!(s.icon != "puzzle", "{} names an icon Lightsmith doesn't have", s.id);
        }
    }
}

/// Installs every plugin from the real public catalog over the internet. Not run by default (it needs the network):
/// cargo test --release -p lightsmith-page-plugins -- --ignored live_catalog
#[test]
#[ignore]
fn live_catalog_installs_and_removes_every_plugin() {
    let home = std::env::temp_dir().join(format!("lightsmith-plugins-live-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let st = Store::new(&home);
    let (entries, problems) = store::fetch_catalog(store::DEFAULT_CATALOG, &store::Net).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    for e in entries.iter().filter(|e| e.works_here()) {
        let m = st.install(e, &store::Net).unwrap_or_else(|err| panic!("{}: {err}", e.id));
        assert_eq!(m.version, e.version);
        st.remove(&e.id).unwrap();
    }
    let left = std::fs::read_dir(&st.dir).unwrap().count();
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(left, 0);
}

/// Every automation plugin's page reads, lists its routines with no problems, and every blank has a label and a kind
/// the view knows. (crates/brain/tests/automation_plugins.rs checks the routines themselves against the brain.)
#[test]
fn shipped_automation_pages_list_their_routines() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("catalog");
    let mut total = 0;
    for id in ["email-automations", "calendar-automations", "office-automations", "file-automations", "web-automations"] {
        let dir = root.join(id);
        let m = rules::parse_manifest(&std::fs::read_to_string(dir.join("plugin.json")).unwrap(), id).unwrap();
        assert_eq!(m.permissions, vec!["brain".to_string()], "{id} asks only for the brain");
        let s = spec::read(&m, &dir, &m.pages[0]).unwrap();
        assert_eq!(s.view, "automations");
        let st = views::automations::state::State::load(&s.data, &dir);
        assert!(st.problems.is_empty(), "{id}: {:?}", st.problems);
        assert!(st.items.len() >= 3, "{id}");
        for it in &st.items {
            assert!(!it.what.is_empty() && !it.needs.is_empty(), "{id}: {}", it.name);
            for a in &it.asks {
                if !a.value.is_empty() {
                    assert!(views::automations::state::check_value(a).is_ok(), "{id}: {} {}", it.name, a.label);
                }
            }
        }
        total += st.items.len();
    }
    assert_eq!(total, 16);
}
