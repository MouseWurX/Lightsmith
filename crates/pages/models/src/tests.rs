// The Models page against recorded brain answers (crates/brain/tests/golden/brains.json: a profile with models here, part
// downloads, found files and your own files) and small made-up ones. No network, no real computer.
use super::state::*;
use super::*;
use serde_json::json;

fn golden() -> Value { serde_json::from_str(include_str!("../../../brain/tests/golden/brains.json")).unwrap() }
fn answer(route: &str) -> Value { golden()[route]["body"].clone() }

fn gpu16() -> Hardware { Hardware { spec: "Example CPU · Example GPU 16 GB · 32 GB RAM".into(), vram_gb: 16.0, ram_gb: 32.0 } }

#[test]
fn fit_reads_graphics_memory_first_and_half_the_ram_without_a_card() {
    let hw = gpu16();
    assert_eq!(fit(6.0, &hw), Fit::Fits);
    assert_eq!(fit(16.0, &hw), Fit::Fits);
    assert_eq!(fit(24.0, &hw), Fit::Partly, "16 GB card plus half of 32 GB RAM");
    assert_eq!(fit(40.0, &hw), Fit::TooLarge);
    let cpu = Hardware { spec: String::new(), vram_gb: 0.0, ram_gb: 16.0 };
    assert_eq!(fit(7.0, &cpu), Fit::Fits);
    assert_eq!(fit(11.0, &cpu), Fit::Partly);
    assert_eq!(fit(13.0, &cpu), Fit::TooLarge);
    assert_eq!(fit(5.0, &Hardware::default()), Fit::Unknown);
    assert_eq!(fit(0.0, &hw), Fit::Unknown);
    // A built-in graphics chip shares system memory: it counts as no card.
    assert_eq!(Hardware::read(&json!({ "integrated": true, "vramGB": 8, "ramGB": 16 })).vram_gb, 0.0);
    assert_eq!(need_gb(&json!({ "sizeGB": 10.0 })), 11.0);
    assert_eq!(need_gb(&json!({ "sizeGB": 10.0, "vramGB": 14 })), 14.0);
    assert_eq!(need_gb(&json!({ "sizeGB": 231.6, "heldGB": 100.0 })), 110.0);
}

#[test]
fn the_recorded_answer_fills_every_tab() {
    let c = Catalog::read(&answer("GET /api/models"));
    let here: Vec<&str> = c.here().iter().map(|m| m.id.as_str()).collect();
    assert!(here.contains(&"gemma4-e4b") && here.contains(&"qwen3-4b"), "{here:?}");
    assert!(c.here().iter().any(|m| m.have == Have::Partial), "part downloads show as incomplete");
    // Your own files come after the catalog's models.
    let first_own = c.here().iter().position(|m| m.own).expect("own files listed");
    assert!(c.here()[first_own..].iter().all(|m| m.own));
    assert_eq!(c.active.iter().find(|(r, _)| r == "bob").map(|x| x.1.as_str()), Some("qwen3-4b"));
    assert_eq!(c.roles_of("qwen3-4b"), vec!["Default model"]);
    assert!(c.found.iter().any(|f| f.name == "mystery-7b.gguf"));
    assert!(c.open_downloads().iter().any(|d| d.id == "z-image-turbo" && d.state == "paused"));
    assert!(!c.open_downloads().iter().any(|d| d.state == "done"));
    assert_eq!(c.categories()[..2], ["chat".to_string(), "coding".to_string()]);
    // The catalog tab lists only models that aren't here, and every one shows facts in the page's words.
    let hw = gpu16();
    let list = c.browse("", "", &hw);
    assert!(!list.is_empty() && list.iter().all(|m| m.have != Have::Installed && !m.own));
    for m in &list { assert!(!m.facts().contains("Bob"), "{}", m.facts()); }
    // Fit order: everything that fits comes before anything that doesn't.
    let fits: Vec<Fit> = list.iter().map(|m| fit(m.need_gb, &hw)).collect();
    assert!(fits.windows(2).all(|w| w[0] <= w[1]), "{fits:?}");
    let coding = c.browse("coding", "", &hw);
    assert!(!coding.is_empty() && coding.iter().all(|m| m.category == "coding"));
    assert!(c.browse("", "gemma 26b", &hw).iter().any(|m| m.id == "gemma4-26b"));
    assert!(c.browse("", "no such model at all", &hw).is_empty());
}

#[test]
fn roles_use_the_pages_own_words() {
    let roles = read_roles(&answer("GET /api/roles"));
    let ids: Vec<&str> = roles.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids[0], "bob");
    assert!(ids.contains(&"speech") && ids.contains(&"embed"), "{ids:?}");
    let bob = &roles[0];
    assert_eq!((bob.label.as_str(), bob.current.as_str()), ("Default model", "qwen3-4b"));
    assert!(!bob.options.iter().any(|o| o.0.is_empty()), "the default model can't be left empty");
    let coding = roles.iter().find(|r| r.id == "tinker").unwrap();
    assert_eq!(coding.options[0], (String::new(), "Same as the default model".into()));
    let speech = roles.iter().find(|r| r.id == "speech").unwrap();
    assert_eq!((speech.label.as_str(), speech.options[0].1.as_str()), ("Text to speech", "None"));
    for r in &roles {
        for text in [&r.label, &r.what].into_iter().chain(r.options.iter().map(|o| &o.1)) {
            assert!(!text.contains("Bob") && !text.contains("brain") && text.is_ascii(), "{}: {text}", r.id);
        }
    }
    assert!(bob.options.iter().any(|o| o.1 == "Plain (local file)"), "{:?}", bob.options);
    // A pick the brain no longer offers stays visible instead of vanishing.
    let r = read_roles(&json!({ "jobs": [{ "id": "tinker", "kind": "llm" }], "options": { "llm": [] }, "current": { "tinker": "gone-7b" } }));
    assert_eq!(r[0].options.last().unwrap().1, "gone-7b (not on this computer)");
}

#[test]
fn blocked_uploaders_never_reach_the_page() {
    let v = json!({
        "models": [
            { "id": "ok", "name": "Fine", "files": [{ "url": "https://huggingface.co/ggml-org/x/resolve/main/a.gguf" }], "status": { "state": "missing", "canDownload": true } },
            { "id": "bad", "name": "Bad", "files": [{ "url": "https://huggingface.co/mir2k/x/resolve/main/a.gguf" }], "status": { "state": "missing", "canDownload": true } },
            { "id": "bad2", "name": "Bad2", "repo": "Timdedid/y", "status": { "state": "missing" } }
        ],
        "extras": [
            { "path": "/m/models--mir2k--x/a.gguf", "name": "a.gguf", "size": 1, "kind": "chat" },
            { "path": "/m/plain.gguf", "name": "plain.gguf", "size": 1, "kind": "chat" }
        ]
    });
    let c = Catalog::read(&v);
    assert_eq!(c.models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), vec!["ok"]);
    assert_eq!(c.blocked, 2);
    assert_eq!(c.found.len(), 1);
    assert!(file_refused("/home/x/hf.co/mir2k/model-Q4.gguf").is_some());
    assert!(file_refused("/home/x/models/qwen3-8b.gguf").is_none());
}

#[test]
fn buttons_send_the_brains_calls() {
    let models = json!({
        "models": [{ "id": "qwen3.5-9b", "files": [{ "role": "gguf" }] }],
        "engines": [{ "id": "llamacpp", "name": "llama.cpp", "installed": true, "available": true }, { "id": "brainengine", "name": "Brain Engine", "installed": false, "available": true }]
    });
    assert_eq!(download_call("qwen3.5-9b", &models), ("/api/models/download", json!({ "ids": ["engine:brainengine", "qwen3.5-9b"] })));
    let here = json!({ "models": [{ "id": "m", "files": [{ "role": "gguf" }] }], "engines": [{ "id": "brainengine", "installed": true }] });
    assert_eq!(download_call("m", &here).1, json!({ "ids": ["m"] }));
    assert_eq!(download_action("pause", "m"), Some(("/api/models/pause", json!({ "id": "m" }))));
    assert_eq!(download_action("retry", "m").unwrap().0, "/api/models/resume");
    assert_eq!(download_action("cancel", "m").unwrap().0, "/api/models/cancel");
    assert_eq!(download_action("explode", "m"), None);
    assert_eq!(role_call("tinker", ""), ("/api/models/role", json!({ "job": "tinker", "value": "" })));
    assert_eq!(use_call("m"), ("/api/models/use", json!({ "id": "m" })));
    assert_eq!(add_call("/m/a.gguf", " Mine "), ("/api/own-models", json!({ "gguf": "/m/a.gguf", "name": "Mine" })));
    assert_eq!(remove_own_call("own-a").0, "/api/own-models/remove");
}

#[test]
fn download_rows_follow_the_event_stream() {
    let mut p = ModelsPage::new();
    p.on_get("models", json!({ "models": [], "downloads": [{ "id": "m", "name": "M", "state": "downloading", "done": 1e9, "total": 4e9, "rate": 5e7, "eta": 60 }] }));
    let d = p.cat.as_ref().unwrap().download("m").unwrap().clone();
    assert_eq!(d.fraction(), 0.25);
    assert_eq!(d.words(), "1.0 GB of 4.0 GB · 50 MB/s · under 2 min left");
    assert!(!p.on_downloads(&json!([{ "id": "m", "state": "downloading", "done": 2e9, "total": 4e9 }])), "still running: no reload");
    assert!(p.on_downloads(&json!([{ "id": "m", "state": "done", "done": 4e9, "total": 4e9 }])), "finished: the models are read again");
    assert!(p.cat.as_ref().unwrap().download("m").is_none());
    assert_eq!(Download::read(&json!({ "state": "failed" })).words(), "Failed. Check your connection, then select Retry.");
    assert_eq!(Download::read(&json!({ "state": "paused", "done": 2e9, "total": 2.06e10 })).words(), "Paused at 2.0 GB of 21 GB");
    assert_eq!(Download::read(&json!({ "state": "paused" })).words(), "Not started yet. Select Resume to start it.");
}

#[test]
fn a_picked_file_is_read_before_it_is_added() {
    let mut p = ModelsPage::new();
    p.adding = Some(Adding { file: "/m/a.gguf".into(), busy: true, ..Default::default() });
    p.on_inspected(Ok(json!({ "file": "/m/a.gguf", "name": "Mine", "arch": "qwen3", "params": 8, "sizeGB": 5.1, "ctxTrain": 40960 })));
    let a = p.adding.clone().unwrap();
    assert_eq!((a.name.as_str(), a.busy), ("Mine", false));
    assert_eq!(a.facts, "Architecture qwen3 · 8 billion parameters · 5.1 GB · 40K context");
    p.on_inspected(Ok(json!({ "error": "Bob can't find that file." })));
    assert_eq!(p.adding.unwrap().error, "The file was not found.");
}

#[test]
fn words_are_plain_and_free_of_emoji() {
    for id in ["bob", "tinker", "ledger", "scout", "reviewer", "painter", "housekeeping", "eyes", "image", "edit", "video", "voice", "speech", "music", "sfx", "embed"] {
        let (a, b) = role_words(id).unwrap();
        assert!(a.is_ascii() && b.is_ascii() && b.ends_with('.'), "{id}");
    }
    for c in ["chat", "coding", "vision", "ocr", "voice", "speech", "images", "video", "music", "embed"] { assert!(category_label(c).is_ascii()); }
    assert_eq!(gb(0.354), "354 MB");
    assert_eq!(gb(5.24), "5.2 GB");
    assert_eq!(gb(17.7), "18 GB");
    assert_eq!(month("2026-03-31").as_deref(), Some("Mar 2026"));
    assert_eq!(month("soon"), None);
    assert_eq!(clean_label("Carded (Bob's own brain)"), "Carded (local file)");
    assert_eq!(clean_label("Whisper base (English)"), "Whisper base (English)");
}

#[test]
fn role_sets_save_the_whole_setting_with_one_change() {
    let mut p = ModelsPage::new();
    p.on_get("roles", answer("GET /api/roles"));
    assert!(p.sets.is_none(), "waits for the settings");
    p.on_get("settings", answer("GET /api/settings"));
    let sets = p.sets.clone().unwrap();
    assert_eq!(sets.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["set:small", "set:gaming", "set:coding", "set:office", "set:deep"]);
    let coding = &sets[2];
    assert_eq!(coding.current, "qwen3.8-27b");
    assert!(coding.options.iter().any(|o| o.0 == "qwen3.8-27b"), "a pick not on the list stays visible");
    assert_eq!(coding.options[0].1, "Not set");
    let (route, body) = set_call(&sets, "gaming", "gemma4-e4b");
    assert_eq!(route, "/api/settings");
    assert_eq!(body, json!({ "sessionBrains": { "small": "gemma4:e4b", "gaming": "gemma4-e4b", "coding": "qwen3.8-27b", "office": "", "deep": "" } }));
}

#[test]
fn cloud_rows_say_where_the_chat_goes_and_whether_it_can_run_privately() {
    let v = json!({ "on": true, "brains": [
        { "id": "cloud:qwen/qwen4-max", "name": "Qwen 4 Max", "service": "Alibaba Cloud (Qwen)", "to": "Alibaba Cloud Model Studio, international region in Singapore.", "open": false, "licence": "", "note": "", "keyFound": false, "keyName": "DASHSCOPE_API_KEY", "inUse": false },
        { "id": "cloud:deepseek/deepseek-flash", "name": "DeepSeek V4.1 Flash", "service": "DeepSeek", "to": "DeepSeek's servers in China.", "open": true, "licence": "MIT", "note": "", "keyFound": true, "keyName": "DEEPSEEK_API_KEY", "inUse": true }
    ] });
    let c = Cloud::read(&v);
    assert!(c.on);
    let q = c.brains[0].lines();
    assert!(q[0].starts_with("Sends your chats to Alibaba Cloud"));
    assert!(q.iter().any(|l| l.starts_with("Cloud only")));
    assert!(q.iter().any(|l| l.contains("DASHSCOPE_API_KEY")));
    let d = c.brains[1].lines();
    assert!(d.iter().any(|l| l.contains("Open model (MIT)")));
    assert!(!d.iter().any(|l| l.contains("Needs your")));
    assert!(c.brains[1].in_use);
    assert_eq!(cloud_use_call("cloud:qwen/qwen4-max"), ("/api/cloud-brains/use", json!({ "id": "cloud:qwen/qwen4-max" })));
}

#[test]
fn programs_read_and_send_the_engine_calls() {
    let c = Catalog::read(&answer("GET /api/models"));
    let p = |id: &str| c.programs.iter().find(|p| p.id == id).unwrap_or_else(|| panic!("{id} listed")).clone();
    assert!(!p("llamacpp").missing.is_empty() && !p("llamacpp").own, "came with the app: nothing to remove");
    assert_eq!((p("brainengine").name.as_str(), p("brainengine").previous.as_str(), p("brainengine").own), ("Lamplight", "brain-engine-29b12300", true));
    assert!(p("sdcpp").held.contains("replaced by an earlier version"));
    // Every program the brain lists has the page's own plain words.
    for p in &c.programs {
        assert!(!p.what.is_empty(), "{} has no words", p.id);
        assert!(!p.what.contains("Bob") && p.what.is_ascii(), "{}: {}", p.id, p.what);
    }
    assert_eq!(program_call("install", "piper"), Some(("/api/models/download", json!({ "ids": ["engine:piper"] }))));
    assert_eq!(program_call("update", "llamacpp").unwrap().1, json!({ "ids": ["engine:llamacpp@newest"] }));
    assert_eq!(program_call("finish", "llamacpp").unwrap().1, json!({ "ids": ["engine:llamacpp@missing"] }));
    assert_eq!(program_call("back", "llamacpp"), Some(("/api/engines/back", json!({ "id": "llamacpp" }))));
    assert_eq!(program_call("uninstall", "piper").unwrap().0, "/api/engines/remove");
    assert_eq!(program_call("explode", "piper"), None);
    // An update in progress is this program's download, whichever version it fetches.
    let c = Catalog::read(&json!({ "downloads": [{ "id": "engine:llamacpp@newest", "state": "downloading" }] }));
    assert!(c.program_download("llamacpp").is_some() && c.program_download("piper").is_none());
}

#[test]
fn a_model_that_is_not_out_yet_says_why_and_the_drive_search_shows_its_result() {
    let c = Catalog::read(&json!({ "models": [{ "id": "m", "name": "M", "notYet": "It is still being tested.", "status": { "state": "missing", "canDownload": true } }], "drivesText": "2 models found." }));
    assert_eq!(c.models[0].not_yet, "It is still being tested.");
    assert_eq!(c.drives, "2 models found.");
}

#[test]
fn the_refusal_switch_asks_first_then_offers_to_keep_the_result() {
    let mut r = refusal::Refusal::default();
    let fresh = json!({ "label": "Example", "on": false, "pending": false, "running": null, "line": "Off.", "why": "", "result": null, "minutes": "10 to 20" });
    r.read(fresh.clone());
    assert!(!r.open);
    r.reply("on", Ok(json!({ "ask": true, "view": fresh })));
    assert!(r.open && r.note.is_none(), "the first switch-on opens the card and changes nothing");
    r.open = false;
    let result = json!({ "before": { "declined": 14, "of": 16 }, "after": { "declined": 1, "of": 16 }, "strength": 0.5, "kl": 0.02, "partly": false, "kept": { "declined": 4, "of": 5, "missing": ["Self-harm"] }, "samples": [] });
    r.read(json!({ "label": "Example", "pending": true, "result": result, "why": "" }));
    assert!(r.open, "a result waiting for Keep or Redo opens the card");
    let words = refusal::found("Example", &result).join(" ");
    assert!(words.contains("14 of 16") && words.contains("1 of 16") && words.contains("strength 0.5") && words.contains("No longer declined: Self-harm."), "{words}");
    assert_eq!(refusal::call("keep").unwrap().1, json!({ "on": true, "keep": true }));
    assert!(refusal::call("close").is_none());
    r.reply("keep", Ok(json!({ "ok": true, "on": true, "how": "reload" })));
    assert!(!r.open && r.note.as_ref().unwrap().1.contains("before your next message"));
}
