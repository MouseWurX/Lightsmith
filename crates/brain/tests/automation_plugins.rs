// The automation plugins (crates/pages/plugins/catalog/*-automations): every routine they ship, with its blanks filled the
// way a person would, comes in through POST /api/routines { bringIn } with no problems, off and waiting for an OK,
// and can then be approved and switched on. This is the same check the Routines editor shows as red marks, so a
// routine that passes here opens clean there. Running them needs Bob's tool runner (not ported; crates/brain/PORT.md).

use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Home_ {
    root: PathBuf,
    brain: Brain,
}

impl Drop for Home_ {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn home(tag: &str) -> Home_ {
    let root = std::env::temp_dir().join(format!("ls-automations-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home/inn/bob")).unwrap();
    std::fs::write(root.join("config.json"), serde_json::to_string(&json!({ "routinesOut": root.join("out") })).unwrap()).unwrap();
    std::fs::write(root.join("home/inn/bob/settings.json"), r#"{ "hands": { "enabled": true, "routines": { "on": true } } }"#).unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    Home_ { brain: Brain::with_machine(h, Machine::test()), root }
}

fn post(b: &Brain, body: Value) -> Reply {
    let r = find(&["routines".to_string()], "POST", "/api/routines").expect("POST /api/routines");
    (r.handle)(b, &Call::post("/api/routines", body))
}

fn read(p: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))).unwrap()
}

/// What a person might type into each kind of blank.
fn sample(kind: &str) -> &'static str {
    match kind {
        "time" => "07:30",
        "days" => "mon, thu",
        "folder" => "C:\\Users\\you\\Downloads",
        "file" => "C:\\Users\\you\\Documents\\budget.xlsx",
        "url" => "https://shop.example/item",
        "text" => "Sample",
        k => panic!("unknown kind of blank {k}"),
    }
}

/// Every (plugin, routine file, filled routine) the automation plugins ship.
fn shipped() -> Vec<(String, String, Value)> {
    let catalog = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pages/plugins/catalog");
    let mut out = Vec::new();
    let mut dirs: Vec<_> = std::fs::read_dir(&catalog).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with("-automations")).collect();
    dirs.sort();
    assert_eq!(dirs, ["calendar-automations", "email-automations", "file-automations", "office-automations", "web-automations"]);
    for id in dirs {
        let dir = catalog.join(&id);
        let page = read(&dir.join(format!("pages/{id}.json")));
        assert_eq!(page["view"], "automations", "{id}");
        for entry in page["data"]["routines"].as_array().unwrap() {
            let file = entry["file"].as_str().unwrap().to_string();
            let mut r = read(&dir.join(&file));
            for a in entry["asks"].as_array().cloned().unwrap_or_default() {
                let optional = a["optional"] == true;
                let typed = a["value"].as_str().unwrap_or("");
                let v = if optional || !typed.is_empty() { typed.to_string() } else { sample(a["kind"].as_str().unwrap()).to_string() };
                let n = r["nodes"].as_array_mut().unwrap().iter_mut().find(|n| n["id"] == a["node"]).unwrap_or_else(|| panic!("{id}/{file}: no node {}", a["node"]));
                n["f"][a["field"].as_str().unwrap()] = json!(v);
            }
            out.push((id.clone(), file, r));
        }
    }
    out
}

#[test]
fn every_shipped_routine_comes_in_clean_and_off() {
    let h = home("clean");
    let all = shipped();
    assert_eq!(all.len(), 16);
    for (id, file, r) in &all {
        let reply = post(&h.brain, json!({ "bringIn": r.to_string() }));
        assert_eq!(reply.status, 200, "{id}/{file}: {}", reply.body);
        let v = &reply.body["routine"];
        assert_eq!(v["problems"], json!([]), "{id}/{file}");
        assert_eq!((v["name"].clone(), v["approved"].clone(), v["on"].clone(), v["from"].clone()), (r["name"].clone(), json!(false), json!(false), json!("file")), "{id}/{file}");
        // The OK card has a start line and says what each step does.
        let lines = v["lines"].as_array().unwrap();
        assert!(lines[0]["text"].as_str().unwrap().starts_with("Starts: "), "{id}/{file}: {lines:?}");
        // Approving it switches it on.
        let on = post(&h.brain, json!({ "approve": v["id"], "hash": v["hash"] }));
        assert_eq!(on.body["routine"]["on"], true, "{id}/{file}: {}", on.body);
    }
}

/// The blanks are what stop a routine from running as shipped: a routine with its blanks left empty shows a red mark
/// for each required one (where the brain checks that field), and only there.
#[test]
fn blanks_left_empty_are_the_only_red_marks() {
    let h = home("blanks");
    let catalog = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pages/plugins/catalog");
    let r = read(&catalog.join("file-automations/routines/tidy-downloads.json"));
    let v = post(&h.brain, json!({ "bringIn": r.to_string() })).body;
    assert_eq!(v["routine"]["problems"], json!([]), "a tool field left empty is the tool's to refuse when run");
    let r = read(&catalog.join("file-automations/routines/new-file-note.json"));
    let v = post(&h.brain, json!({ "bringIn": r.to_string() })).body;
    assert_eq!(v["routine"]["problems"], json!([{ "node": "n1", "text": "Give the whole path of the folder to watch." }]));
    let r = read(&catalog.join("web-automations/routines/price-watch.json"));
    let v = post(&h.brain, json!({ "bringIn": r.to_string() })).body;
    assert_eq!(v["routine"]["problems"], json!([{ "node": "n1", "text": "Give the page's address, starting with https://." }]));
}
