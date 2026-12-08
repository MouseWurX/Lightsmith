//! The automations view without a window: reading the page file's list, the blanks a person fills in, the routine
//! text that goes to the brain, and what each reply means. Tested in `tests` below.
//!
//! Page file data (`"view": "automations"`):
//!
//!   { "intro": "...",
//!     "routines": [ { "file": "routines/morning-inbox.json", "needs": ["mail"],
//!                     "asks": [ { "node": "n1", "field": "at", "label": "Time", "kind": "time", "value": "07:30",
//!                                 "optional": false, "hint": "..." } ] } ] }
//!
//! - file: a routine in the brain's own routine format (`bobRoutine`), inside the plugin's folder. Its `name` and
//!   `what` are what the card shows, so the file is the one place they are written.
//! - needs: what the routine uses that the person sets up once (NEEDS). Shown on the card; the brain checks it again
//!   when the routine runs.
//! - asks: blanks filled in before the routine is added: the value goes into that node's field. kind is one of KINDS.
//!
//! Adding sends `POST /api/routines { bringIn }` with the filled routine. The brain saves it as a new routine,
//! switched off and waiting for the person's OK in the Routines editor; nothing runs until then.
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;

/// What a routine can need, and the words the card shows for each.
pub const NEEDS: &[(&str, &str)] = &[
    ("mail", "Reads your email, read-only. Turn on email reading and connect your account in Settings, Tools and permissions."),
    ("calendar", "Reads your calendar, read-only. Turn on calendar reading and add your calendar link in Settings, Tools and permissions."),
    ("files", "Works in a folder. Turn on Files and allow that folder in Settings, Tools and permissions."),
    ("office", "Reads or converts office files. Turn on Office documents and converting in Settings, Tools and permissions."),
    ("web", "Reads web pages and search results. Nothing is posted or signed in to."),
];

/// Kinds of blank and how each is checked.
pub const KINDS: &[&str] = &["time", "days", "folder", "file", "url", "text"];

const DAYS: &[&str] = &["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
const MAX_ROUTINE_BYTES: u64 = 64 * 1024;
const MAX_ROUTINES: usize = 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub node: String,
    pub field: String,
    pub label: String,
    pub kind: String,
    pub hint: String,
    pub optional: bool,
    /// What the person has typed (starts as the page file's value).
    pub value: String,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub file: String,
    pub name: String,
    pub what: String,
    pub needs: Vec<String>,
    pub asks: Vec<Ask>,
    /// The routine as the file holds it.
    pub routine: Value,
}

/// A request the view runs through `Ctx::spawn`.
#[derive(Debug, Clone, PartialEq)]
pub enum Req {
    Get { tag: &'static str, path: &'static str },
    Post { tag: String, path: &'static str, body: Value },
}

#[derive(Default)]
pub struct State {
    pub intro: String,
    pub items: Vec<Item>,
    /// Problems reading the page file or a routine file (shown at the foot of the page).
    pub problems: Vec<String>,
    /// Names of the routines the brain has, to show which of these are already added.
    pub have: BTreeSet<String>,
    /// The brain's Routines switch (None until the first answer).
    pub routines_on: Option<bool>,
    pub loaded: bool,
    pub load_error: String,
    /// The item being added.
    pub busy: Option<usize>,
    /// The item whose blanks are open.
    pub open: Option<usize>,
    /// (good, text) after an add.
    pub note: Option<(bool, String)>,
}

impl State {
    /// Reads the page file's data and the routine files it names from the plugin's folder `dir`.
    pub fn load(data: &Value, dir: &Path) -> State {
        let mut st = State { intro: data.get("intro").and_then(Value::as_str).unwrap_or("").to_string(), ..State::default() };
        let list = data.get("routines").and_then(Value::as_array).cloned().unwrap_or_default();
        if list.len() > MAX_ROUTINES {
            st.problems.push(format!("Only the first {MAX_ROUTINES} routines are shown."));
        }
        for entry in list.iter().take(MAX_ROUTINES) {
            match read_item(entry, dir) {
                Ok(it) if st.items.iter().any(|x| x.name == it.name) => st.problems.push(format!("Two routines are named \"{}\".", it.name)),
                Ok(it) => st.items.push(it),
                Err(e) => st.problems.push(e),
            }
        }
        st
    }

    pub fn fetch(&self) -> Req { Req::Get { tag: "list", path: "/api/routines" } }

    pub fn added(&self, i: usize) -> bool { self.items.get(i).is_some_and(|it| self.have.contains(&it.name)) }

    /// The first blank of item `i` that isn't filled in right, as words for the person.
    pub fn check(&self, i: usize) -> Option<String> {
        self.items.get(i)?.asks.iter().find_map(|a| check_value(a).err().map(|e| format!("{}: {e}", a.label)))
    }

    /// The request that adds item `i`, or the reason it can't be added yet.
    pub fn add(&mut self, i: usize) -> Result<Req, String> {
        if self.busy.is_some() {
            return Err("Wait for the routine being added.".into());
        }
        let it = self.items.get(i).ok_or("No such routine.")?;
        if let Some(e) = self.check(i) {
            return Err(e);
        }
        let r = filled(it)?;
        self.busy = Some(i);
        self.note = None;
        Ok(Req::Post { tag: format!("add:{i}"), path: "/api/routines", body: json!({ "bringIn": serde_json::to_string(&r).unwrap_or_default() }) })
    }

    pub fn on_reply(&mut self, tag: &str, result: Result<Value, String>) {
        if tag == "list" {
            match result {
                Ok(v) => {
                    self.loaded = true;
                    self.load_error.clear();
                    self.take_list(&v);
                }
                Err(e) => self.load_error = format!("The brain didn't answer ({e})."),
            }
            return;
        }
        let Some(i) = tag.strip_prefix("add:").and_then(|n| n.parse::<usize>().ok()) else { return };
        self.busy = None;
        let name = self.items.get(i).map(|it| it.name.clone()).unwrap_or_default();
        match result {
            Ok(v) => {
                self.take_list(&v);
                if let Some(n) = v.pointer("/routine/name").and_then(Value::as_str) {
                    self.have.insert(n.to_string());
                }
                self.open = None;
                let fix = v.pointer("/routine/problems").and_then(Value::as_array).map_or(0, Vec::len);
                self.note = Some((true, if fix == 0 {
                    format!("Added \"{name}\" to Routines, switched off. Open it in Routines, look it over and approve it to switch it on.")
                } else {
                    format!("Added \"{name}\" to Routines, switched off. It has {} to fix in Routines before it can be approved.", if fix == 1 { "1 thing".to_string() } else { format!("{fix} things") })
                }));
            }
            Err(e) => self.note = Some((false, format!("\"{name}\" wasn't added: {e}"))),
        }
    }

    fn take_list(&mut self, v: &Value) {
        if let Some(on) = v.get("on").and_then(Value::as_bool) {
            self.routines_on = Some(on);
        }
        if let Some(list) = v.get("list").and_then(Value::as_array) {
            self.have = list.iter().filter_map(|r| r.get("name").and_then(Value::as_str)).map(str::to_string).collect();
        }
    }
}

/// The words for one need, or None for a need this Lightsmith doesn't know.
pub fn need_words(need: &str) -> Option<&'static str> { NEEDS.iter().find(|(k, _)| *k == need).map(|(_, w)| *w) }

fn read_item(entry: &Value, dir: &Path) -> Result<Item, String> {
    let file = entry.get("file").and_then(Value::as_str).ok_or("A routine entry has no \"file\".")?.to_string();
    crate::rules::valid_inner_path("routine file", &file)?;
    let path = dir.join(&file);
    let md = std::fs::symlink_metadata(&path).map_err(|_| format!("{file} is missing."))?;
    if !md.is_file() || md.len() > MAX_ROUTINE_BYTES {
        return Err(format!("{file} must be a plain file of at most 64 KB."));
    }
    let raw = std::fs::read_to_string(&path).map_err(|e| format!("{file} can't be read ({e})."))?;
    let routine: Value = serde_json::from_str(raw.strip_prefix('\u{feff}').unwrap_or(&raw)).map_err(|e| format!("{file} isn't valid JSON ({e})."))?;
    if routine.get("bobRoutine").and_then(Value::as_i64) != Some(1) {
        return Err(format!("{file} isn't a routine (format 1)."));
    }
    let text = |k: &str| routine.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let name = text("name");
    if name.is_empty() || name.chars().count() > 80 {
        return Err(format!("{file} needs a name of 1 to 80 characters."));
    }
    let needs: Vec<String> = entry.get("needs").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    if let Some(n) = needs.iter().find(|n| need_words(n).is_none()) {
        return Err(format!("{file}: unknown need \"{n}\"."));
    }
    let mut asks = Vec::new();
    for a in entry.get("asks").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
        let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let ask = Ask {
            node: s("node"),
            field: s("field"),
            label: s("label"),
            kind: s("kind"),
            hint: s("hint"),
            optional: a.get("optional").and_then(Value::as_bool).unwrap_or(false),
            value: s("value"),
        };
        if !KINDS.contains(&ask.kind.as_str()) {
            return Err(format!("{file}: blank \"{}\" has an unknown kind \"{}\".", ask.label, ask.kind));
        }
        if ask.label.is_empty() || ask.field.is_empty() || node_index(&routine, &ask.node).is_none() {
            return Err(format!("{file}: a blank names a node or field the routine doesn't have."));
        }
        asks.push(ask);
    }
    Ok(Item { file, name, what: text("what"), needs, asks, routine })
}

fn node_index(r: &Value, id: &str) -> Option<usize> {
    r.get("nodes")?.as_array()?.iter().position(|n| n.get("id").and_then(Value::as_str) == Some(id))
}

/// The routine with every blank's value in its field.
pub fn filled(it: &Item) -> Result<Value, String> {
    let mut r = it.routine.clone();
    for a in &it.asks {
        let i = node_index(&r, &a.node).ok_or("The routine changed; install the plugin again.")?;
        let f = r["nodes"][i].get_mut("f").filter(|f| f.is_object());
        let v = clean_value(a);
        match f {
            Some(f) => { f[&a.field] = json!(v); }
            None => { r["nodes"][i]["f"] = json!({ a.field.clone(): v }); }
        }
    }
    Ok(r)
}

/// The value as it goes into the routine: trimmed, and days written the way the brain reads them ("mon, thu").
pub fn clean_value(a: &Ask) -> String {
    let v = a.value.trim();
    if a.kind == "days" {
        return v.split([',', ' ']).filter(|d| !d.is_empty()).map(|d| d.to_ascii_lowercase()).collect::<Vec<_>>().join(", ");
    }
    if a.kind == "time" {
        if let Some((h, m)) = v.split_once(':') {
            return format!("{:0>2}:{m}", h.trim());
        }
    }
    v.to_string()
}

/// Checks one blank. Err is the words to show beside it.
pub fn check_value(a: &Ask) -> Result<(), &'static str> {
    let v = a.value.trim();
    if v.is_empty() {
        return if a.optional { Ok(()) } else { Err("fill this in") };
    }
    if v.chars().count() > 400 || v.chars().any(char::is_control) {
        return Err("too long, or holds a line break");
    }
    match a.kind.as_str() {
        "time" => {
            let ok = v.split_once(':').is_some_and(|(h, m)| {
                let (h, m) = (h.trim(), m.trim());
                (1..=2).contains(&h.len()) && m.len() == 2 && h.bytes().chain(m.bytes()).all(|c| c.is_ascii_digit())
                    && h.parse::<u32>().is_ok_and(|x| x < 24) && m.parse::<u32>().is_ok_and(|x| x < 60)
            });
            if ok { Ok(()) } else { Err("a time like 07:30 (24-hour clock)") }
        }
        "days" => {
            let days: Vec<String> = v.split([',', ' ']).filter(|d| !d.is_empty()).map(|d| d.to_ascii_lowercase()).collect();
            if !days.is_empty() && days.iter().all(|d| DAYS.contains(&d.as_str())) { Ok(()) } else { Err("days like mon, wed, fri") }
        }
        "folder" | "file" => {
            let b = v.as_bytes();
            let whole = v.starts_with('/') || (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'));
            if whole { Ok(()) } else if a.kind == "folder" { Err("the whole path of the folder, like C:\\Users\\you\\Downloads") } else { Err("the whole path of the file") }
        }
        "url" => {
            let l = v.to_ascii_lowercase();
            if (l.starts_with("https://") || l.starts_with("http://")) && !v.contains(' ') { Ok(()) } else { Err("an address starting with https://") }
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ls-automations-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("routines")).unwrap();
        d
    }

    fn routine(name: &str) -> Value {
        json!({ "bobRoutine": 1, "id": "brief", "name": name, "what": "Sums up the day.",
            "nodes": [ { "id": "n1", "kind": "trigger.time", "x": 40, "y": 80, "f": { "type": "daily", "at": "07:30" } },
                       { "id": "n2", "kind": "out.chat", "x": 320, "y": 80, "f": { "text": "Hello" } } ],
            "wires": [ { "from": "n1", "out": "then", "to": "n2" } ] })
    }

    fn ask(kind: &str, value: &str, optional: bool) -> Ask {
        Ask { node: "n1".into(), field: "at".into(), label: "Time".into(), kind: kind.into(), hint: String::new(), optional, value: value.into() }
    }

    #[test]
    fn loads_routines_and_their_blanks() {
        let d = dir("load");
        std::fs::write(d.join("routines/a.json"), routine("Morning brief").to_string()).unwrap();
        std::fs::write(d.join("routines/b.json"), "{ not json").unwrap();
        let data = json!({ "intro": "Hi", "routines": [
            { "file": "routines/a.json", "needs": ["mail"], "asks": [ { "node": "n1", "field": "at", "label": "Time", "kind": "time", "value": "07:30" } ] },
            { "file": "routines/b.json" },
            { "file": "../outside.json" },
            { "file": "routines/a.json", "needs": ["teleport"] } ] });
        let st = State::load(&data, &d);
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(st.intro, "Hi");
        assert_eq!(st.items.len(), 1);
        assert_eq!((st.items[0].name.as_str(), st.items[0].what.as_str()), ("Morning brief", "Sums up the day."));
        assert_eq!(st.items[0].asks[0].value, "07:30");
        assert_eq!(st.problems.len(), 3, "{:?}", st.problems);
    }

    #[test]
    fn blanks_are_checked_by_kind() {
        assert!(check_value(&ask("time", "7:05", false)).is_ok());
        assert!(check_value(&ask("time", "24:00", false)).is_err());
        assert!(check_value(&ask("time", "7.30", false)).is_err());
        assert!(check_value(&ask("days", "mon, Thu fri", false)).is_ok());
        assert!(check_value(&ask("days", "monday", false)).is_err());
        assert!(check_value(&ask("folder", "C:\\Users\\me\\Downloads", false)).is_ok());
        assert!(check_value(&ask("folder", "/home/me/Downloads", false)).is_ok());
        assert!(check_value(&ask("folder", "Downloads", false)).is_err());
        assert!(check_value(&ask("url", "https://shop.example/item", false)).is_ok());
        assert!(check_value(&ask("url", "shop.example", false)).is_err());
        assert!(check_value(&ask("text", "", true)).is_ok());
        assert!(check_value(&ask("text", "", false)).is_err());
        assert!(check_value(&ask("text", "a\nb", false)).is_err());
        assert_eq!(clean_value(&ask("days", "Mon thu", false)), "mon, thu");
        assert_eq!(clean_value(&ask("time", " 7:05 ", false)), "07:05");
    }

    #[test]
    fn adding_sends_the_filled_routine_and_reads_the_answer() {
        let d = dir("add");
        std::fs::write(d.join("routines/a.json"), routine("Morning brief").to_string()).unwrap();
        let data = json!({ "routines": [ { "file": "routines/a.json", "asks": [ { "node": "n1", "field": "at", "label": "Time", "kind": "time", "value": "" } ] } ] });
        let mut st = State::load(&data, &d);
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(st.add(0).unwrap_err(), "Time: fill this in");
        st.items[0].asks[0].value = "6:45".into();
        let Req::Post { tag, path, body } = st.add(0).unwrap() else { panic!("a post") };
        assert_eq!((tag.as_str(), path), ("add:0", "/api/routines"));
        let sent: Value = serde_json::from_str(body["bringIn"].as_str().unwrap()).unwrap();
        assert_eq!(sent["nodes"][0]["f"]["at"], "06:45");
        assert_eq!(sent["bobRoutine"], 1);
        assert!(st.add(0).is_err(), "one add at a time");
        st.on_reply(&tag, Ok(json!({ "on": false, "list": [ { "name": "Morning brief" } ], "routine": { "name": "Morning brief", "problems": [] } })));
        assert!(st.added(0));
        assert_eq!(st.routines_on, Some(false));
        let (good, words) = st.note.clone().unwrap();
        assert!(good && words.contains("switched off"), "{words}");
        assert!(st.busy.is_none());
    }

    #[test]
    fn a_refused_add_says_why_and_the_list_marks_added_ones() {
        let d = dir("refuse");
        std::fs::write(d.join("routines/a.json"), routine("Week ahead").to_string()).unwrap();
        let mut st = State::load(&json!({ "routines": [ { "file": "routines/a.json" } ] }), &d);
        let _ = std::fs::remove_dir_all(&d);
        st.on_reply("list", Ok(json!({ "on": true, "list": [ { "name": "Week ahead" } ] })));
        assert!(st.loaded && st.added(0));
        let Ok(Req::Post { tag, .. }) = st.add(0) else { panic!() };
        st.on_reply(&tag, Err("Routines can only be made on this computer.".into()));
        let (good, words) = st.note.clone().unwrap();
        assert!(!good && words.contains("wasn't added"), "{words}");
        st.on_reply("list", Err("connection refused".into()));
        assert!(st.load_error.contains("didn't answer"));
    }
}
