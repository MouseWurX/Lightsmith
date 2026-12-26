// Models of your own (Bob's src/own-models-routes.js and own-models.js pickFile): a .gguf already on this computer
// joins the model list under "Your own", runs on the engine from where it is, and is never moved, copied or deleted;
// Remove only takes it off the list. Routes POST /api/own-models/pick, /api/own-models/inspect, /api/own-models and
// /api/own-models/remove, group "model-writes", this computer only.
//
// What a file says about itself (models.rs inspect_own), the saved list (config::clean_own_models) and the ids
// (models.rs own_id) were already ported for the model list and the Lab. The file picker is the system's own: PowerShell's
// OpenFileDialog on Windows, AppleScript's choose file on a Mac, zenity or kdialog on Linux, run through `Outside` so
// tests pass a fake. Deliberate differences from Bob: plain wording ("this computer", "the list") in the answers.

use crate::config::{self, Settings};
use crate::js::{self, get};
use crate::outside::Outside;
use crate::{models, Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::time::Duration;

const NOT_HERE: &str = "Models of your own can only be added or removed on this computer itself, not from a phone.";
/// How long the picker may stay open (Node: 10 minutes).
const PICK_WAIT: Duration = Duration::from_secs(600);

fn title(kind: &str) -> &'static str {
    match kind {
        "mmproj" => "Pick its picture reader (mmproj .gguf), or Cancel for none",
        "docs" => "Pick a document or chat log for the lesson builder",
        "any" => "Pick a file to send",
        _ => "Pick the model file (.gguf)",
    }
}

/// own-models.js pickFileArgs for the kinds this route offers (gguf, mmproj, docs) and for Mesh's file sending (any): the programs to try, in order.
pub fn pick_file_args(kind: &str, platform: &str) -> Vec<(String, Vec<String>)> {
    let t = title(kind);
    let any = matches!(kind, "docs" | "any");
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    if platform == "win32" {
        let filter = if kind == "any" { "$d.Filter = 'All files (*.*)|*.*'" } else if any { "$d.Filter = 'Documents and chat logs|*.txt;*.md;*.docx;*.doc;*.odt;*.rtf;*.pdf;*.epub;*.html;*.htm;*.json;*.jsonl|All files (*.*)|*.*'" } else { "$d.Filter = 'Model files (*.gguf)|*.gguf'" };
        let script = [
            "[Console]::OutputEncoding = [Text.Encoding]::UTF8",
            "Add-Type -AssemblyName System.Windows.Forms",
            "Add-Type -AssemblyName System.Drawing",
            "$owner = New-Object System.Windows.Forms.Form -Property @{ TopMost = $true; ShowInTaskbar = $false; StartPosition = 'Manual'; Location = New-Object System.Drawing.Point(-32000, -32000); Size = New-Object System.Drawing.Size(1, 1) }",
            "$owner.Show()",
            "$owner.Activate()",
            "$d = New-Object System.Windows.Forms.OpenFileDialog",
            &format!("$d.Title = '{t}'"),
            filter,
            "$d.Multiselect = $false",
            "if ($d.ShowDialog($owner) -eq 'OK') { [Console]::Out.Write($d.FileName) }",
            "$owner.Dispose()",
        ]
        .join("; ");
        return vec![("powershell.exe".into(), vec!["-NoProfile".into(), "-STA".into(), "-ExecutionPolicy".into(), "Bypass".into(), "-Command".into(), script])];
    }
    if platform == "darwin" {
        return vec![("/usr/bin/osascript".into(), vec!["-e".into(), format!("POSIX path of (choose file with prompt \"{t}\")")])];
    }
    let mut zen = s(&["--file-selection", "--title", t]);
    if !any {
        zen.push("--file-filter=Model files (*.gguf) | *.gguf *.GGUF".into());
    }
    let kde = s(&["--getopenfilename", ".", if any { "*|All files" } else { "*.gguf|Model files" }, "--title", t]);
    vec![("zenity".into(), zen), ("kdialog".into(), kde)]
}

/// own-models.js pickFile: the path picked, "" when cancelled, or Err(the words to show).
pub fn pick_file(kind: &str, platform: &str, out: &dyn Outside) -> Result<String, String> {
    let tries = pick_file_args(kind, platform);
    let env = BTreeMap::new();
    if platform == "linux" {
        for (exe, args) in &tries {
            match out.start(exe, args, &env, b"", PICK_WAIT) {
                Err(e) if e.contains("ENOENT") => continue,
                Err(_) => return Ok(String::new()),
                Ok(r) if r.code != Some(0) => return Ok(String::new()),
                Ok(r) => return Ok(js::trim(&String::from_utf8_lossy(&r.stdout)).to_string()),
            }
        }
        return Err("No file picker (zenity or kdialog) on this computer. Type the file's path instead.".into());
    }
    if platform != "win32" && platform != "darwin" {
        return Err("Picking a file this way only works on Windows, Mac and Linux. Type the file's path instead.".into());
    }
    let (exe, args) = &tries[0];
    let r = out.start(exe, args, &env, b"", PICK_WAIT);
    let said = match &r {
        Ok(r) => js::trim(&String::from_utf8_lossy(&r.stdout)).to_string(),
        Err(_) => String::new(),
    };
    let failed = !matches!(&r, Ok(x) if x.code == Some(0));
    if platform == "darwin" && failed {
        let err = match &r {
            Ok(x) => String::from_utf8_lossy(&x.stderr).into_owned(),
            Err(e) => e.clone(),
        };
        if err.contains("-128") {
            return Ok(String::new());
        }
    }
    if failed && said.is_empty() {
        return Err(format!("{} file picker didn't open. Type the file's path instead.", if platform == "darwin" { "The Mac's" } else { "Windows'" }));
    }
    Ok(said.trim_end_matches('/').to_string())
}

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn inspect(file: &str) -> Value {
    models::inspect_model(file).unwrap_or_else(|e| json!({ "error": e }))
}

/// POST /api/own-models/pick: the system's file picker; a model file is looked into as well.
pub fn pick(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "A file can only be picked on this computer itself.");
    }
    let bd = body(c);
    let kind = match get(&bd, "kind").and_then(Value::as_str) {
        Some(k @ ("mmproj" | "docs")) => k,
        _ => "gguf",
    };
    match pick_file(kind, &b.machine.platform, b.outside.as_ref()) {
        Err(e) => Reply::ok(json!({ "error": e })),
        Ok(f) if f.is_empty() => Reply::ok(json!({ "file": "" })),
        Ok(f) => {
            let mut out = Map::new();
            out.insert("file".into(), json!(f));
            if kind == "gguf" {
                if let Value::Object(o) = inspect(&f) {
                    out.extend(o);
                }
            }
            Reply::ok(Value::Object(out))
        }
    }
}

/// POST /api/own-models/inspect: what a file says about itself, or why it can't be added.
pub fn inspect_route(_b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, NOT_HERE);
    }
    let bd = body(c);
    Reply::ok(inspect(&js::string_or_empty(get(&bd, "file"))))
}

/// POST /api/own-models: add a file to the list (with its picture reader, if one was picked).
pub fn add(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, NOT_HERE);
    }
    let bd = body(c);
    let seen = match models::inspect_model(&js::string_or_empty(get(&bd, "gguf"))) {
        Ok(v) => v,
        Err(e) => return Reply::err(400, &e),
    };
    let mm = js::string_or_empty(get(&bd, "mmproj"));
    if !mm.is_empty() {
        if let Err(e) = models::inspect_own(&mm) {
            return Reply::err(400, &format!("The picture reader: {e}"));
        }
    }
    let cfg = b.cfg();
    let list = config::clean_own_models(cfg.get("ownModels"));
    let file = js::string_or_empty(get(&seen, "file"));
    if list.iter().any(|o| js::string_or_empty(get(o, "gguf")).to_lowercase() == file.to_lowercase()) {
        return Reply::err(400, "That file is already on the list.");
    }
    let asked = js::trim(&js::string_or_empty(get(&bd, "name"))).to_string();
    let name = if asked.is_empty() { js::string_or_empty(get(&seen, "name")) } else { asked };
    let mut all = list.clone();
    all.push(json!({ "id": models::own_id(&name, &list), "name": name, "gguf": file, "mmproj": mm }));
    let next = config::clean_own_models(Some(&Value::Array(all)));
    if next.len() == list.len() {
        return Reply::err(400, "That one couldn't be added (the list is full, or the name is empty).");
    }
    if let Err(e) = Settings::open(&b.home, &b.machine).save(&json!({ "ownModels": next })) {
        return Reply::err(500, &e.to_string());
    }
    let added = next.last().cloned().unwrap_or(Value::Null);
    Reply::ok(json!({ "ownModels": next, "added": added }))
}

/// POST /api/own-models/remove: only the list entry goes; the file stays. Any job using it is emptied (the main pick
/// takes over).
pub fn remove(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, NOT_HERE);
    }
    let bd = body(c);
    let cfg = b.cfg();
    let list = config::clean_own_models(cfg.get("ownModels"));
    let Some(gone) = list.iter().find(|o| get(&bd, "id").is_some_and(|id| o["id"] == *id)).cloned() else {
        return Reply::err(404, "That model isn't on the list.");
    };
    let cleared: Vec<String> = cfg.get("models").and_then(Value::as_object).map(|m| m.iter().filter(|(_, v)| **v == gone["id"]).map(|(k, _)| k.clone()).collect()).unwrap_or_default();
    let left: Vec<Value> = list.into_iter().filter(|o| o["id"] != gone["id"]).collect();
    let mut patch = json!({ "ownModels": left });
    if !cleared.is_empty() {
        patch["models"] = Value::Object(cleared.iter().map(|k| (k.clone(), json!(""))).collect());
    }
    if let Err(e) = Settings::open(&b.home, &b.machine).save(&patch) {
        return Reply::err(500, &e.to_string());
    }
    Reply::ok(json!({ "ownModels": patch["ownModels"], "cleared": cleared }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::WebReply;
    use crate::runner::Ran;
    use std::sync::Mutex;

    /// A computer whose programs answer as told: (program, Ok(code, stdout, stderr) or Err).
    struct Progs(Vec<(&'static str, Result<(i32, &'static str, &'static str), &'static str>)>, Mutex<Vec<String>>);
    impl Outside for Progs {
        fn run(&self, _: &str, _: &[String], _: Duration) -> Option<String> {
            None
        }
        fn get(&self, _: &str, _: &[(String, String)]) -> Result<WebReply, String> {
            Err("no web".into())
        }
        fn start(&self, exe: &str, _: &[String], _: &BTreeMap<String, String>, _: &[u8], _: Duration) -> Result<Ran, String> {
            self.1.lock().unwrap().push(exe.to_string());
            match self.0.iter().find(|p| p.0 == exe) {
                None => Err(format!("spawn {exe} ENOENT")),
                Some((_, Err(e))) => Err(e.to_string()),
                Some((_, Ok((code, out, err)))) => Ok(Ran { code: Some(*code), stdout: out.as_bytes().to_vec(), stderr: err.as_bytes().to_vec() }),
            }
        }
    }

    #[test]
    fn linux_tries_zenity_then_kdialog() {
        let p = Progs(vec![("kdialog", Ok((0, "/m/x.gguf\n", "")))], Mutex::new(vec![]));
        assert_eq!(pick_file("gguf", "linux", &p).unwrap(), "/m/x.gguf");
        assert_eq!(*p.1.lock().unwrap(), ["zenity", "kdialog"]);
        let p = Progs(vec![("zenity", Ok((1, "", "")))], Mutex::new(vec![]));
        assert_eq!(pick_file("gguf", "linux", &p).unwrap(), "", "cancelled");
        let p = Progs(vec![], Mutex::new(vec![]));
        assert!(pick_file("gguf", "linux", &p).unwrap_err().contains("zenity or kdialog"));
    }

    #[test]
    fn windows_and_mac_pickers() {
        let p = Progs(vec![("powershell.exe", Ok((0, "C:\\m\\x.gguf", "")))], Mutex::new(vec![]));
        assert_eq!(pick_file("gguf", "win32", &p).unwrap(), "C:\\m\\x.gguf");
        let p = Progs(vec![("powershell.exe", Err("spawn powershell.exe ENOENT"))], Mutex::new(vec![]));
        assert!(pick_file("gguf", "win32", &p).unwrap_err().starts_with("Windows' file picker"));
        let p = Progs(vec![("/usr/bin/osascript", Ok((1, "", "execution error: User canceled. (-128)")))], Mutex::new(vec![]));
        assert_eq!(pick_file("mmproj", "darwin", &p).unwrap(), "");
        let p = Progs(vec![("/usr/bin/osascript", Ok((0, "/Users/x/m.gguf\n", "")))], Mutex::new(vec![]));
        assert_eq!(pick_file("gguf", "darwin", &p).unwrap(), "/Users/x/m.gguf");
        assert!(pick_file("gguf", "android", &p).unwrap_err().contains("Windows, Mac and Linux"));
        let a = pick_file_args("docs", "win32");
        assert!(a[0].1[5].contains("Documents and chat logs"));
        assert!(pick_file_args("gguf", "linux")[0].1.iter().any(|x| x.contains("*.gguf")));
    }

    #[test]
    fn a_file_is_added_once_and_removed_from_its_jobs() {
        let dir = std::env::temp_dir().join(format!("ls-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home/inn/bob")).unwrap();
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        let gguf = dir.join("My-Remix-9B-Q4_K_M.gguf");
        crate::engine::gguf::write_fixture(&gguf, &[("general.architecture".into(), json!("qwen3")), ("general.name".into(), json!("My Remix 9B"))], &[], 4096).unwrap();
        let home = crate::home::Home::from_env(&|k| match k {
            "BOB_CONFIG" => Some(dir.join("config.json").to_string_lossy().into()),
            "BOB_AGENT_DIR" => Some(dir.join("home").to_string_lossy().into()),
            _ => None,
        })
        .unwrap();
        let b = Brain::with_machine(home, crate::config::Machine::test());
        let post = |path: &str, body: Value| {
            let mut c = Call::get(path);
            c.method = "POST".into();
            c.body = Some(body);
            c.local = true;
            match path {
                "/api/own-models/inspect" => inspect_route(&b, &c),
                "/api/own-models" => add(&b, &c),
                _ => remove(&b, &c),
            }
        };
        let file = gguf.to_string_lossy().into_owned();
        let seen = post("/api/own-models/inspect", json!({ "file": file }));
        assert_eq!(seen.body["name"], "My Remix 9B");
        assert_eq!(seen.body["params"], 9.0);
        assert_eq!(post("/api/own-models/inspect", json!({ "file": "relative.gguf" })).body["error"], "That isn't a .gguf file.");
        let r = post("/api/own-models", json!({ "gguf": file }));
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.body["added"]["id"], "own-my-remix-9b");
        assert_eq!(post("/api/own-models", json!({ "gguf": file })).body["error"], "That file is already on the list.");
        assert_eq!(post("/api/own-models", json!({ "gguf": "/nowhere/x.gguf" })).status, 400);
        // Make default takes a file of your own, though the catalogue has no entry to switch to.
        let mut c = Call::get("/api/models/use");
        c.method = "POST".into();
        c.body = Some(json!({ "id": "own-my-remix-9b" }));
        c.local = true;
        let r = crate::model_writes::pick(&b, &c);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(b.cfg()["models"]["bob"], "own-my-remix-9b");
        assert_eq!(b.cfg()["llamacpp"]["models"]["own-my-remix-9b"], json!(file));
        // A converter's leftover name gives way to the file's.
        let hf = dir.join("Wick-35B-IQ3.gguf");
        crate::engine::gguf::write_fixture(&hf, &[("general.architecture".into(), json!("qwen3")), ("general.name".into(), json!("Hf")), ("general.size_label".into(), json!("256x23B"))], &[], 4096).unwrap();
        assert_eq!(post("/api/own-models/inspect", json!({ "file": hf.to_string_lossy() })).body["name"], "Wick-35B-IQ3");
        Settings::open(&b.home, &b.machine).save(&json!({ "models": { "tinker": "own-my-remix-9b" } })).unwrap();
        let r = post("/api/own-models/remove", json!({ "id": "own-my-remix-9b" }));
        assert_eq!(r.body, json!({ "ownModels": [], "cleared": ["bob", "tinker"] }));
        assert_eq!(b.cfg()["models"]["tinker"], "");
        assert!(gguf.exists(), "the file itself is never touched");
        assert_eq!(post("/api/own-models/remove", json!({ "id": "own-my-remix-9b" })).status, 404);
        let _ = std::fs::remove_dir_all(&dir);
    }

}
