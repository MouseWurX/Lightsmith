// The lesson builder's survey (lab_survey.rs, POST /api/lab/build/survey) on test files: plain text, Markdown, web
// pages, chat logs of every shape Bob knows, files it skips, held-back passages, duplicates, and documents read
// through a fake LibreOffice, compared answer for answer with Bob's own surveyBuild.
//
// This test runs without libtest (harness = false in Cargo.toml) so that its own program can be LibreOffice's Python:
// copied into the test home as `python`, it answers each job as Bob's office-uno.py would, from the document's own
// words (fake_python below). No LibreOffice is ever run, and nothing reaches the internet.
//
// Compared live with Bob (tests/lab/node-survey.mjs) when BOB_APP names his app folder; without it the answers
// recorded last time (tests/golden/lab-survey.json) stand in. Recording needs a computer where a script that starts
// with #!/usr/bin/env node runs (Node's fake Python).
//   Record: BOB_APP=<bob>/app LIGHTSMITH_RECORD=1 cargo test --release -p lightsmith-brain --test lab_survey

#[path = "support/bob.rs"]
mod bob;

use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply, ROUTES};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const HERE: &str = env!("CARGO_MANIFEST_DIR");
const SURVEY: &str = "/api/lab/build/survey";

// ---------------------------------------------------------------- the fake Python

/// What the fake says for a document, from its first words (the same in node-survey's fake).
fn fake_python() {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    let job: Value = serde_json::from_str(&input).unwrap();
    let text = String::from_utf8_lossy(&std::fs::read(job["src"].as_str().unwrap()).unwrap()).into_owned();
    let say = |v: Value| println!("{v}");
    // A line when it starts and one when it ends, when the test asks (SURVEY_HELPERS_LOG).
    let log = |what: &str| {
        if let Ok(f) = std::env::var("SURVEY_HELPERS_LOG") {
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(f).unwrap();
            writeln!(f, "{what} {}", std::process::id()).unwrap();
        }
    };
    log("start");
    if text.starts_with("KIND:calc") {
        say(json!({ "ok": true, "kind": "calc" }));
    } else if let Some(rest) = text.strip_prefix("FAIL:") {
        say(json!({ "ok": false, "error": rest.split('\n').next().unwrap_or("").trim() }));
    } else if text.starts_with("CRASH") {
        eprint!("Traceback (most recent call last):\nModuleNotFoundError: No module named 'uno'\n");
        log("end");
        std::process::exit(1);
    } else if text.starts_with("SILENT") {
        eprint!("something broke\nthe last words\n");
        log("end");
        std::process::exit(1);
    } else if text.starts_with("EMPTY") {
        say(json!({ "ok": true, "kind": "writer", "text": "" }));
    } else {
        println!("starting");
        say(json!({ "ok": true, "kind": "writer", "text": text }));
    }
    log("end");
}

const NODE_FAKE: &str = r#"#!/usr/bin/env node
const fs = require('fs');
let input = '';
const say = (o) => process.stdout.write(JSON.stringify(o) + '\n');
process.stdin.on('data', (d) => { input += d; });
process.stdin.on('end', () => {
  const job = JSON.parse(input);
  const text = fs.readFileSync(job.src, 'utf8');
  if (text.startsWith('KIND:calc')) say({ ok: true, kind: 'calc' });
  else if (text.startsWith('FAIL:')) say({ ok: false, error: text.slice(5).split('\n')[0].trim() });
  else if (text.startsWith('CRASH')) { process.stderr.write("Traceback (most recent call last):\nModuleNotFoundError: No module named 'uno'\n"); process.exit(1); }
  else if (text.startsWith('SILENT')) { process.stderr.write('something broke\nthe last words\n'); process.exit(1); }
  else if (text.startsWith('EMPTY')) say({ ok: true, kind: 'writer', text: '' });
  else { process.stdout.write('starting\n'); say({ ok: true, kind: 'writer', text }); }
});
"#;

// ---------------------------------------------------------------- the files

const WORDS: [&str; 24] = ["kettle", "hill", "river", "garden", "lantern", "window", "harbour", "meadow", "bridge", "orchard", "village", "candle", "market", "valley", "letter", "forest", "station", "cottage", "island", "workshop", "library", "kitchen", "mountain", "pebble"];

/// Prose: `n` sentences, different for each seed.
fn prose(seed: usize, n: usize) -> String {
    (0..n)
        .map(|i| {
            let w = |k: usize| WORDS[(seed * 7 + i * 5 + k * 3) % WORDS.len()];
            format!("The {} near the {} stood quiet while the {} waited for {} light.", w(0), w(1), w(2), w(3))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Paragraphs of prose (each about 13 words a sentence).
fn paras(seed: usize, count: usize, sentences: usize) -> String {
    (0..count).map(|i| prose(seed * 31 + i, sentences)).collect::<Vec<_>>().join("\n\n")
}

struct Files {
    root: PathBuf,
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn put(p: &Path, s: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, s).unwrap();
}

fn files(tag: &str) -> Files {
    let root = std::env::temp_dir().join(format!("ls-survey-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let n = root.join("notes");
    put(&n.join("kettle.txt"), &paras(1, 9, 6));
    put(&n.join("copy.txt"), &paras(1, 9, 6));
    put(&n.join("long.txt"), &prose(2, 60));
    put(&n.join("tiny.txt"), "Only a few words here.");
    put(&n.join("log.txt"), &(0..60).map(|i| format!("12:{i:02} ok 0x{i:04x} 99.{i}")).collect::<Vec<_>>().join("\n"));
    put(&n.join("page.html"), &format!("<html><head><style>p {{ color: red }}</style><script>var x = 1;</script></head><body><h1>Notes</h1><p>{}</p><br/><div>{} &amp; more &lt;here&gt; &quot;quoted&quot; &#39;single&#39;&nbsp;end.</div></body></html>", prose(3, 12), prose(4, 10)));
    put(&n.join("readme.md"), &format!("<!-- a note -->\n# Title\n\n![badge](https://example.com/b.svg) See [the guide](https://example.com/guide) for **more**.\n\n## Part\n\n{}\n\n`code` and _words_ and ***strong***.\n\n{}", prose(5, 14), prose(6, 12)));
    put(&n.join("secret.md"), &format!("{}\n\nmy password: hunter22 is here.", prose(7, 10)));
    put(&n.join("home.txt"), &format!("{} The files sit in /home/owner/notes for now.", prose(8, 10)));
    put(&n.join("card.txt"), &format!("{} Pay with 4111 1111 1111 1111 today.", prose(9, 10)));
    put(&n.join("serial.txt"), &format!("{} Serial 1234 5678 9012 3456 is fine.", prose(10, 10)));
    put(&n.join("mail.txt"), &format!("{} Write to someone@example.org soon.", prose(11, 10)));
    put(&n.join("lan.txt"), &format!("{} The box is at {}.7 on the network.", prose(12, 10), ["192", "168", "1"].join(".")));
    put(&n.join("key.txt"), &format!("{} The key is hf_{} there.", prose(13, 10), "a1b2c3d4e5f6g7h8i9j0"));
    put(&n.join("picture.png"), "not really a picture");
    put(&n.join("data.csv"), "a,b\n1,2\n");
    put(&n.join("other.xyz"), "something");
    put(&n.join(".hidden.txt"), &prose(14, 20));
    put(&n.join("node_modules").join("x.txt"), &prose(15, 20));
    put(&n.join("~$lock.txt"), &prose(16, 20));
    put(&n.join("deeper").join("more.txt"), &paras(17, 3, 5));

    let c = root.join("chats");
    let gpt = json!([
        { "title": "Sky", "current_node": "c", "mapping": {
            "a": { "parent": null, "message": { "author": { "role": "user" }, "content": { "parts": ["Why is the sky blue today?"] }, "create_time": 1 } },
            "b": { "parent": "a", "message": { "author": { "role": "assistant" }, "content": { "parts": ["Light scatters more at short wavelengths, so blue fills the sky."] }, "create_time": 2 } },
            "h": { "parent": "b", "message": { "author": { "role": "user" }, "content": { "parts": ["hidden note"] }, "metadata": { "is_visually_hidden_from_conversation": true } } },
            "c": { "parent": "h", "message": { "author": { "role": "assistant" }, "content": { "parts": ["And at sunset the long path turns it red."] }, "create_time": 3 } } } },
        { "title": "No branch", "mapping": {
            "2": { "message": { "author": { "role": "assistant" }, "content": { "parts": [{ "text": "Bread rises because yeast makes gas." }] }, "create_time": 20 } },
            "1": { "message": { "author": { "role": "user" }, "content": { "text": "Why does bread rise?" }, "create_time": 10 } },
            "x": { "message": { "author": { "role": "system" }, "content": { "parts": ["system words"] }, "create_time": 5 } } } },
    ]);
    put(&c.join("gpt.json"), &gpt.to_string());
    let claude = json!([{ "uuid": "u1", "name": "Tides", "chat_messages": [
        { "sender": "human", "text": "What makes the tides?" },
        { "sender": "assistant", "text": "", "content": [{ "type": "text", "text": "The moon pulls the sea" }, { "type": "tool_use", "text": "skip me" }, { "text": "toward it, twice a day." }] },
        { "sender": "human", "content": "And the sun?" },
        { "sender": "assistant", "content": { "text": "It helps a little, at spring tides." } },
    ] }]);
    put(&c.join("claude.json"), &claude.to_string());
    let webui = json!([{ "id": "w1", "title": "Bees", "chat": { "history": { "currentId": "m3", "messages": {
        "m1": { "role": "user", "content": "How do bees find flowers?", "parentId": null },
        "m2": { "role": "assistant", "content": "They follow scent and colour, and they dance to share the way.", "parentId": "m1" },
        "m3": { "role": "assistant", "content": [{ "text": "A second answer the person picked last time." }], "parentId": "m1" } } } } }]);
    put(&c.join("webui.json"), &webui.to_string());
    let bob = json!({ "messages": [
        { "role": "user", "text": "Plan my garden for spring", "content": "ignored" },
        { "role": "assistant", "tool_calls": [{ "id": 1 }], "content": "" },
        { "role": "tool", "content": "tool words" },
        { "role": "assistant", "content": "Start with peas and lettuce, they like the cool weeks.", "rating": "up" },
        { "role": "user", "content": [{ "text": "And later" }, "in summer?"] },
        { "role": "assistant", "content": "Beans and squash, once the soil is warm." },
    ] });
    put(&c.join("bob.json"), &bob.to_string());
    let lines = [
        json!({ "mapping": { "a": { "message": { "author": { "role": "user" }, "content": { "parts": ["First line question?"] } } }, "b": { "message": { "author": { "role": "assistant" }, "content": { "parts": ["First line answer with words."] } } } } }).to_string(),
        "{ not json".to_string(),
        String::new(),
        json!([{ "role": "user", "content": "Second line question" }, { "role": "assistant", "content": "Second line answer, also fine." }]).to_string(),
    ];
    put(&c.join("lines.jsonl"), &lines.join("\r\n"));
    let talk = "Asker: Can you help me fix the shelf?\nHelper: Of course, first check the screws are tight.\nAsker: They are loose.\n  And one is missing.\nHelper: Then tighten them and replace the missing one.\nGuest: hello\n[10:02] Asker: Thanks!\nHelper: Glad to help with the shelf today.\n";
    put(&c.join("talk.txt"), talk);
    put(&c.join("short-talk.txt"), "Asker: one\nHelper: ok\nAsker: two\nHelper: fine\n");
    put(&c.join("broken.json"), "not json at all {");
    put(&c.join("names.json"), &json!({ "people": ["a", "b"] }).to_string());
    put(&c.join("zero.json"), "0");

    let d = root.join("docs");
    for i in 0..44 {
        let ext = ["docx", "odt", "pdf", "rtf"][i % 4];
        let body = match i {
            3 => "KIND:calc".to_string(),
            5 => "FAIL: The file is locked by another program".to_string(),
            7 => "CRASH".to_string(),
            9 => "SILENT".to_string(),
            11 => "EMPTY".to_string(),
            13 => "Too short.".to_string(),
            _ => paras(100 + i, 4, 4),
        };
        put(&d.join(format!("d{i:02}.{ext}")), &body);
    }
    std::fs::create_dir_all(root.join("owner")).unwrap();
    Files { root }
}

/// A brain whose user folder is `owner` and, when `office` is set, with a LibreOffice (a fake soffice and this
/// program as its Python).
fn brain(f: &Files, office: bool) -> Brain {
    brain_with(f, office, None)
}

fn brain_with(f: &Files, office: bool, helpers_log: Option<&Path>) -> Brain {
    let home = f.root.join("home");
    std::fs::create_dir_all(home.join("inn/bob")).unwrap();
    std::fs::write(f.root.join("config.json"), "{}").unwrap();
    let p = |x: &Path| x.to_string_lossy().into_owned();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(p(&f.root.join("config.json"))),
        "BOB_AGENT_DIR" => Some(p(&home)),
        _ => None,
    })
    .unwrap();
    let mut m = Machine { home_dir: f.root.join("owner"), ..Machine::test() };
    if cfg!(windows) {
        m.platform = "win32".into();
    }
    if office {
        let (soffice, python) = office_files(f);
        m.env.insert("BOB_SOFFICE".into(), p(&soffice));
        m.env.insert("BOB_OFFICE_PYTHON".into(), p(&python));
    }
    if let Some(l) = helpers_log {
        m.env.insert("SURVEY_HELPERS_LOG".into(), p(l));
    }
    Brain::with_machine(h, m)
}

fn office_files(f: &Files) -> (PathBuf, PathBuf) {
    let dir = f.root.join("office");
    std::fs::create_dir_all(&dir).unwrap();
    let soffice = dir.join("soffice");
    std::fs::write(&soffice, "").unwrap();
    let python = dir.join(format!("python{}", std::env::consts::EXE_SUFFIX));
    if !python.exists() {
        std::fs::copy(std::env::current_exe().unwrap(), &python).unwrap();
    }
    (soffice, python)
}

fn post(b: &Brain, body: Value) -> Reply {
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let r = find(&groups, "POST", SURVEY).expect("a ported route");
    (r.handle)(b, &Call::post(SURVEY, body))
}

/// Every file under `dir` with its size and bytes, to see the survey wrote nothing. LibreOffice's own working folder
/// (`office-profile`) is left out: LibreOffice writes it on every run, and Lightsmith writes its no-data-out settings
/// there first (src/no_data_out.rs); none of it is the person's.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() && p.file_name().is_some_and(|n| n == "office-profile") {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((p.to_string_lossy().into_owned(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

// ---------------------------------------------------------------- the tests

fn cases(f: &Files) -> Value {
    let p = |parts: &[&str]| {
        let mut x = f.root.clone();
        for s in parts {
            x = x.join(s);
        }
        x.to_string_lossy().into_owned()
    };
    let all = ["material", "voice", "chats"];
    json!([
        { "name": "notes", "office": false, "build": { "name": "Notes", "kinds": all, "count": 120, "items": [{ "path": p(&["notes"]), "skill": "Kitchen" }] } },
        { "name": "chats", "office": false, "build": { "kinds": ["chats", "voice"], "count": 5000, "items": [{ "path": p(&["chats"]) }] } },
        { "name": "documents-without-office", "office": false, "build": { "kinds": all, "items": [{ "path": p(&["docs"]), "skill": "Papers" }] } },
        { "name": "documents", "office": true, "build": { "kinds": ["material"], "count": 20, "items": [{ "path": p(&["docs"]), "skill": "Papers" }] } },
        { "name": "picked-one-by-one", "office": false, "build": { "kinds": all, "count": "40", "items": [
            { "path": p(&["notes", "kettle.txt"]), "skill": "Zeta" },
            { "path": format!("\"{}\"", p(&["chats", "talk.txt"])), "skill": "2024" },
            { "path": p(&["notes", "page.html"]), "skill": "toString" },
            { "path": p(&["notes"]), "skill": "Notes" },
            { "path": p(&["notes", "missing.txt"]) },
            { "path": "   " },
            null,
            { "path": 7 },
        ] } },
        { "name": "one-file", "office": false, "build": { "kinds": ["voice"], "items": { "path": p(&["notes", "long.txt"]) } } },
        { "name": "nothing", "office": false, "build": {} },
        { "name": "no-kinds", "office": false, "build": { "kinds": ["dreams"], "items": [{ "path": p(&["notes", "kettle.txt"]) }] } },
    ])
}

fn the_survey_matches_bob() {
    let f = files("match");
    let cases = cases(&f);
    let mut mine = serde_json::Map::new();
    for c in cases.as_array().unwrap() {
        let b = brain(&f, c["office"].as_bool().unwrap());
        let r = post(&b, json!({ "build": c["build"] }));
        assert_eq!(r.status, 200, "{}: {}", c["name"], r.body);
        mine.insert(c["name"].as_str().unwrap().into(), r.body);
    }
    let mine = Value::Object(mine);
    let app = bob::app("src/lab-build-read.js");
    let golden_dir = Path::new(HERE).join("tests/golden");
    let golden_file = golden_dir.join("lab-survey.json");
    let against = bob::against(app.as_deref(), &golden_dir);
    let want: Value = match &app {
        Some(app) => {
            let (soffice, _) = office_files(&f);
            let fake = f.root.join("office").join("node-python");
            std::fs::write(&fake, NODE_FAKE).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let spec = json!({ "home": f.root.join("owner"), "agentDir": f.root.join("home"), "soffice": soffice, "python": fake, "cases": cases });
            let sf = f.root.join("cases.json");
            let of = f.root.join("node.json");
            std::fs::write(&sf, spec.to_string()).unwrap();
            let st = std::process::Command::new("node").arg(Path::new(HERE).join("tests/lab/node-survey.mjs")).arg(app).arg(&sf).arg(&of).status().expect("node");
            assert!(st.success(), "node-survey.mjs failed");
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&of).unwrap()).unwrap();
            if std::env::var("LIGHTSMITH_RECORD").as_deref() == Ok("1") {
                bob::record(&golden_dir, app);
                std::fs::write(&golden_file, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
            }
            v
        }
        None => serde_json::from_str(&std::fs::read_to_string(&golden_file).expect("tests/golden/lab-survey.json (record with BOB_APP)")).unwrap(),
    };
    for (name, w) in want.as_object().unwrap() {
        if mine[name] != *w {
            for (k, x) in w.as_object().unwrap() {
                assert_eq!(&mine[name][k], x, "{name}.{k}: {against}");
            }
        }
        assert_eq!(&mine[name], w, "{name}: {against}");
    }
    assert_eq!(mine.as_object().unwrap().len(), want.as_object().unwrap().len(), "{against}");
    println!("    {against}");
}

fn the_survey_reads_and_writes_nothing() {
    let f = files("quiet");
    let log = f.root.with_file_name(format!("ls-survey-helpers-{}.log", std::process::id()));
    let _ = std::fs::remove_file(&log);
    let b = brain_with(&f, true, Some(&log));
    let before = snapshot(&f.root);
    let r = post(&b, json!({ "build": { "kinds": ["material"], "items": [{ "path": f.root.join("docs").to_string_lossy() }, { "path": f.root.join("notes").to_string_lossy() }] } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body["officeOk"], json!(true));
    assert_eq!(r.body["estimated"], json!(4), "44 documents: 40 read, 4 counted by size");
    assert_eq!(snapshot(&f.root), before, "the survey changed a file");
    // Each document's helper has ended: the survey only answers once every one has, one at a time.
    let lines = std::fs::read_to_string(&log).unwrap_or_default();
    let _ = std::fs::remove_file(&log);
    let seq: Vec<&str> = lines.lines().map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(seq.len(), 80, "40 documents read, each helper started and ended: {lines}");
    assert!(seq.chunks(2).all(|p| p == ["start", "end"]), "helpers overlapped or one didn't end: {lines}");
    let skipped: Vec<String> = r.body["skipped"].as_array().unwrap().iter().map(|s| s["why"].as_str().unwrap().to_string()).collect();
    assert!(skipped.iter().any(|w| w.contains("can't find its office bridge (uno)")), "{skipped:?}");
    assert!(skipped.iter().any(|w| w == "LibreOffice stopped without an answer. the last words"), "{skipped:?}");
    assert!(skipped.iter().any(|w| w == "The file is locked by another program"), "{skipped:?}");
}

fn the_survey_checks() {
    let f = files("checks");
    let b = brain(&f, false);
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let route = find(&groups, "POST", SURVEY).expect("a ported route");
    assert_eq!(route.group, "lab-jobs");
    let mut far = Call::post(SURVEY, json!({ "build": {} }));
    far.local = false;
    let r = (route.handle)(&b, &far);
    assert_eq!((r.status, r.body["error"].as_str()), (403, Some("Lab jobs can only be started on this replicant matrix itself for now.")));
    let r = post(&b, json!({ "build": null }));
    assert_eq!(r.status, 400);
    assert!(r.body["error"].as_str().unwrap().contains("Cannot read properties of null (reading 'items')"), "{}", r.body);
    let r = post(&b, json!({}));
    assert_eq!((r.status, r.body["files"].clone(), r.body["wouldLearn"].as_str().map(|s| s.starts_with("From 0 files (about 0 words), about 1 lessons: nothing yet"))), (200, json!(0), Some(true)), "{}", r.body);
}

fn main() {
    let exe = std::env::current_exe().unwrap();
    let stem = exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if stem == "python" {
        fake_python();
        return;
    }
    let _ = std::io::stdout().flush();
    let tests: [(&str, fn()); 3] = [
        ("the survey matches Bob's", the_survey_matches_bob),
        ("the survey reads and writes nothing", the_survey_reads_and_writes_nothing),
        ("the survey's checks", the_survey_checks),
    ];
    let filter: Option<String> = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    let mut failed = vec![];
    let mut ran = 0;
    for (name, f) in tests.iter() {
        if filter.as_ref().is_some_and(|x| !name.contains(x.as_str())) {
            continue;
        }
        ran += 1;
        match std::panic::catch_unwind(f) {
            Ok(()) => println!("test {name} ... ok"),
            Err(_) => {
                println!("test {name} ... FAILED");
                failed.push(*name);
            }
        }
    }
    println!("\ntest result: {}. {} passed; {} failed", if failed.is_empty() { "ok" } else { "FAILED" }, ran - failed.len(), failed.len());
    if !failed.is_empty() {
        std::process::exit(1);
    }
}
