// Add a set from Hugging Face (POST /api/lab/library/add), through a fake Fetch held in memory: nothing reaches the
// internet. Checks the card's licence is kept, a redirect off huggingface.co is followed without the key, the
// downloaded file is removed after, and Hugging Face's refusals read as Node's words.

use lightsmith_brain::outside::{Cut, Fetch, Opened};
use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply, ROUTES};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// A made-up key, never a real one.
const KEY: &str = "hf_madeUpKeyForTests000";

/// One address's answer: (address, status, headers, body).
type Page = (String, u16, Vec<(String, String)>, Vec<u8>);

/// Answers by address: (status, headers, body). Every request is noted with whether it carried the key.
#[derive(Default)]
struct Fake {
    pages: Vec<Page>,
    asked: Mutex<Vec<(String, bool)>>,
}

impl Fetch for Fake {
    fn open(&self, method: &str, url: &str, headers: &[(String, String)], _cut: &Arc<Cut>) -> Result<Opened, String> {
        assert_eq!(method, "GET");
        let keyed = headers.iter().any(|(k, v)| k == "authorization" && v == &format!("Bearer {KEY}"));
        self.asked.lock().unwrap().push((url.to_string(), keyed));
        let (_, status, h, body) = self.pages.iter().find(|p| p.0 == url).cloned().unwrap_or((String::new(), 404, vec![], vec![]));
        Ok(Opened { status, headers: h, body: Box::new(std::io::Cursor::new(body)) })
    }
}

struct Home_ {
    root: PathBuf,
    brain: Brain,
    fake: Arc<Fake>,
}

impl Drop for Home_ {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn home(tag: &str, pages: Vec<Page>, key: bool) -> Home_ {
    let root = std::env::temp_dir().join(format!("ls-libhf-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home").join("inn").join("bob")).unwrap();
    std::fs::write(root.join("config.json"), "{}").unwrap();
    std::fs::write(root.join("home").join("inn").join("bob").join("settings.json"), "{}").unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    let mut m = Machine::test();
    if key {
        m.env.insert("HF_TOKEN".into(), KEY.into());
    }
    let mut brain = Brain::with_machine(h, m);
    let fake = Arc::new(Fake { pages, ..Fake::default() });
    brain.fetch = fake.clone();
    Home_ { root, brain, fake }
}

fn add(b: &Brain, body: Value) -> Reply {
    let mut c = Call::get("/api/lab/library/add");
    c.method = "POST".into();
    c.body = Some(body);
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let r = find(&groups, "POST", "/api/lab/library/add").expect("a ported route");
    (r.handle)(b, &c)
}

fn page(url: &str, status: u16, headers: &[(&str, &str)], body: &str) -> Page {
    (url.into(), status, headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), body.as_bytes().to_vec())
}

const CARD: &str = "https://huggingface.co/api/datasets/someone/chats";
const FILE: &str = "https://huggingface.co/datasets/someone/chats/resolve/main/data/train_1.jsonl";
const CDN: &str = "https://cdn.example.org/blob/train.jsonl";

fn lessons() -> String {
    [r#"{"messages":[{"role":"user","content":"Hi?"},{"role":"assistant","content":"Hello."}]}"#, r#"{"instruction":"Add 2 and 2.","output":"4"}"#, r#"{"nothing":1}"#].join("\n") + "\n"
}

#[test]
fn a_set_comes_down_with_its_licence() {
    let h = home(
        "ok",
        vec![
            page(CARD, 200, &[], r#"{"cardData":{"license":["apache-2.0","mit"]},"siblings":[{"rfilename":"data/train_1.jsonl"}]}"#),
            page(FILE, 302, &[("location", CDN)], ""),
            page(CDN, 200, &[], &lessons()),
        ],
        true,
    );
    let r = add(&h.brain, json!({ "from": "someone/chats:data/train_1.jsonl" }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body, json!({ "id": "added-chats", "name": "chats", "count": 2, "skipped": 1, "license": "apache-2.0" }));
    let dir = h.root.join("home").join("inn").join("bob").join("lab").join("lessons").join("added-chats");
    let added: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("added.json")).unwrap()).unwrap();
    assert_eq!(added["source"], "someone/chats");
    assert_eq!(added["link"], "https://huggingface.co/datasets/someone/chats");
    assert_eq!(added["privateOnly"], false);
    assert!(dir.join("parts.json").exists());
    let downloads = h.root.join("home").join("inn").join("bob").join("lab").join("downloads");
    assert_eq!(std::fs::read_dir(&downloads).map(|d| d.count()).unwrap_or(0), 0, "the downloaded file stays");
    // The key went to huggingface.co only, never to the address it was sent on to.
    let asked = h.fake.asked.lock().unwrap().clone();
    assert_eq!(asked, vec![(CARD.to_string(), true), (FILE.to_string(), true), (CDN.to_string(), false)]);
    // Nothing written holds the key.
    for f in ["added.json", "lessons.jsonl", "parts.json", "toolsets.json"] {
        assert!(!std::fs::read_to_string(dir.join(f)).unwrap().contains(KEY), "{f} holds the key");
    }
}

#[test]
fn refusals_read_as_node_says() {
    let h = home("no", vec![page(CARD, 401, &[], "")], false);
    let r = add(&h.brain, json!({ "from": "someone/chats:train.jsonl" }));
    assert_eq!((r.status, r.body["error"].clone()), (400, json!("This one is private or gated. Put your own HF_TOKEN in your environment, accept its terms on its page, and look again.")));
    let h = home("gone", vec![], false);
    let r = add(&h.brain, json!({ "from": "https://huggingface.co/datasets/someone/chats/blob/main/train.jsonl" }));
    assert_eq!(r.body["error"], "Hugging Face has no dataset called someone/chats.");
    let h = home("file", vec![page(CARD, 200, &[], r#"{"siblings":[{"rfilename":"listed.jsonl"},{"rfilename":"data.parquet"}]}"#)], true);
    let r = add(&h.brain, json!({ "from": "someone/chats:missing.jsonl" }));
    assert_eq!(r.body["error"], "someone/chats has no file called missing.jsonl.");
    // Listed on the card, but not there when asked for.
    let r = add(&h.brain, json!({ "from": "someone/chats:listed.jsonl" }));
    assert_eq!(r.body["error"], "That file isn't in the set. Check its name on the set's Files page.");
    let r = add(&h.brain, json!({ "from": "someone/chats:data.parquet" }));
    assert!(r.body["error"].as_str().unwrap().starts_with("Name one .jsonl or .json file in the set"), "{}", r.body);
    let card_off = home("moved", vec![page(CARD, 301, &[("location", "https://huggingface.co/api/datasets/other/chats")], "")], false);
    let r = add(&card_off.brain, json!({ "from": "someone/chats:train.jsonl" }));
    assert_eq!(r.body["error"], "Hugging Face couldn't be reached from this replicant matrix.");
}
