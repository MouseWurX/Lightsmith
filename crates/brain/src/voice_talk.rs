// Voice, the rest of slice 14 (voice-routes.js, talk.js, stt.js, hearing.js): the Talk with Bob switches and the xAI
// key (POST /api/talk), forgetting the voice samples made here (POST /api/voice/samples/clear), and the ways of
// hearing and speaking that are web calls: Bob's own ears (a small Lamplight on the processor, engine/ears.rs),
// Ollama's hearing, an OpenAI-style address in config.json, and Talk with Bob through xAI with Bob's own way taking
// over when xAI fails. voice_run.rs keeps the routes that hear and speak and calls in here for these ways.
//
// No data out by default: xAI is used only when the person picks it in Settings (after its privacy card) and saves
// their own key; Ollama only when "Use Ollama too" is on; the address only when written into config.json by hand.
// Web calls have a connect limit only (Lightsmith's rule), where Node gives xAI 30 seconds, the address 60 and Ollama
// 90 in all.

use crate::engine::ears::{self, Hearing};
use crate::js::{self, get};
use crate::outside::{Cut, Fetch};
use crate::settings_write::privacy_stop;
use crate::voice::{self, Ask};
use crate::{config, secret_box, Brain, Call, Reply};
use serde_json::{json, Value};
use std::io::Read;

// ---------------------------------------------------------------- POST /api/talk, /api/voice/samples/clear

/// POST /api/talk: Talk with Bob's switches, and the xAI key saved or forgotten (only on this computer). Turning xAI
/// on shows its privacy card first (428) until the page sends the change again with the card confirmed.
pub fn post_talk(b: &Brain, c: &Call) -> Reply {
    let bd = c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}));
    let mut s = config::Settings::open(&b.home, &b.machine);
    if bd.get("talkCloud").and_then(Value::as_str) == Some("xai") && s.cfg.get("talkCloud").and_then(Value::as_str) != Some("xai") {
        let ok: Vec<&str> = c.privacy_ok.split(',').map(str::trim).filter(|x| !x.is_empty()).collect();
        if let Some(stop) = privacy_stop(vec!["talk-cloud"], &ok) {
            return stop;
        }
    }
    let saved = (|| -> std::io::Result<()> {
        if let Some(on) = bd.get("talkWithBob").and_then(Value::as_bool) {
            s.save(&json!({ "talkWithBob": on }))?;
        }
        if bd.get("talkCloud").is_some_and(Value::is_string) {
            s.save(&json!({ "talkCloud": voice::clean_cloud(bd.get("talkCloud")) }))?;
        }
        if bd.get("talkCloudVoice").is_some_and(Value::is_string) {
            s.save(&json!({ "talkCloudVoice": voice::clean_cloud_voice(bd.get("talkCloudVoice")) }))?;
        }
        Ok(())
    })();
    if let Err(e) = saved {
        return Reply::err(409, &e.to_string());
    }
    let forget = bd.get("forgetXaiKey") == Some(&json!(true));
    if bd.get("xaiKey").is_some_and(Value::is_string) || forget {
        if !c.local {
            return Reply::err(403, "The xAI key can only be saved on this computer.");
        }
        let value = if forget { String::new() } else { js::string_or_empty(get(&bd, "xaiKey")) };
        let lock_on = s.cfg.get("lockSecrets") != Some(&json!(false));
        if let Err(e) = secret_box::save_key(&b.home.data_dir, lock_on, &b.locked_box(), voice::XAI_KEY, &value) {
            return Reply::err(409, &match e {
                secret_box::KeyNotSaved::Stuck(_) | secret_box::KeyNotSaved::NoBox => e.words(),
                _ => "Couldn't save the key.".into(),
            });
        }
    }
    Reply::ok(voice::talk_view(&b.cfg(), &b.machine))
}

/// POST /api/voice/samples/clear: forget the samples made on this computer (they're made again on the next click).
pub fn post_samples_clear(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "This can only be done on this computer.");
    }
    let _ = std::fs::remove_dir_all(voice::cache_dir(&b.cfg()));
    Reply::ok(json!({ "ok": true }))
}

// ---------------------------------------------------------------- web calls

/// A form's body as undici's FormData writes it: each part in order, a file part carrying `file`'s bytes.
pub fn multipart(form: &[(String, String)], file: &[u8]) -> (String, Vec<u8>) {
    let digits: String = crate::agent::live::random_bytes(11).iter().map(|b| char::from(b'0' + b % 10)).collect();
    let boundary = format!("----formdata-lightsmith-{digits}");
    let mut out = Vec::new();
    for (name, value) in form {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        // A file part is written in Ask as "<file name>;<type>;<bytes>".
        let parts: Vec<&str> = value.splitn(3, ';').collect();
        if name == "file" && parts.len() == 3 {
            out.extend_from_slice(format!("Content-Disposition: form-data; name=\"{name}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n", parts[0], parts[1]).as_bytes());
            out.extend_from_slice(file);
        } else {
            out.extend_from_slice(format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}").as_bytes());
        }
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), out)
}

/// One request sent (JSON or a form with the recording) and its answer read whole: (status, bytes). Err is Node's
/// "fetch failed" when nothing answered.
pub fn send(fetch: &dyn Fetch, ask: &Ask, wav: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let mut headers: Vec<(String, String)> = ask.headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let body = match &ask.json {
        Some(j) => serde_json::to_vec(j).unwrap_or_default(),
        None if !ask.form.is_empty() => {
            let (kind, bytes) = multipart(&ask.form, wav);
            headers.push(("content-type".into(), kind));
            bytes
        }
        None => Vec::new(),
    };
    let mut o = fetch.send_web("POST", &ask.url, &headers, &body, &Cut::new()).map_err(|_| "fetch failed".to_string())?;
    let mut got = Vec::new();
    o.body.read_to_end(&mut got).map_err(|_| "terminated".to_string())?;
    Ok((o.status, got))
}

fn ok(status: u16) -> bool {
    (200..300).contains(&status)
}

fn parse(bytes: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("Unexpected token in JSON ({e})"))
}

/// Ollama's hearing or an OpenAI-style address (stt.js viaOllama, viaHttp): the words heard, cleaned.
pub fn web_hear(fetch: &dyn Fetch, ask: &Ask, wav: &[u8]) -> Result<String, String> {
    let (status, bytes) = send(fetch, ask, wav)?;
    let text = || js::slice(&String::from_utf8_lossy(&bytes), 200);
    if ask.json.is_some() {
        if !ok(status) {
            return Err(format!("Couldn't transcribe that (Ollama {status}: {})", text()));
        }
        let j = parse(&bytes)?;
        let said = j.get("message").and_then(|m| m.get("content")).filter(|v| js::truthy(Some(v)));
        return Ok(voice::clean(&said.map(|v| js::string(Some(v))).unwrap_or_default()));
    }
    if !ok(status) {
        return Err(format!("Speech service returned {status}: {}", text()));
    }
    let j = parse(&bytes)?;
    let said = [j.get("text"), j.get("transcript")].into_iter().flatten().find(|v| !v.is_null());
    Ok(voice::clean(&said.map(|v| js::string(Some(v))).unwrap_or_default()))
}

/// Bob's own ears (stt.js transcribe's last way, hearing.js hear): the ears started if they aren't up, then asked.
pub fn ears_hear(b: &Brain, cfg: &Value, model: &str, language: &str, wav: &[u8]) -> Result<String, String> {
    let Some(cmap) = cfg.as_object() else { return Err(voice::NO_EARS.into()) };
    let files = config::catalog_file_for(cmap, model);
    let file = |k: &str| files.as_ref().and_then(|f| f.get(k)).and_then(Value::as_str).filter(|p| std::path::Path::new(p).exists()).map(String::from);
    // A start needs the brain and its reader here; ears already up for this brain carry on (Node checks on start).
    let cmd = match (file("gguf"), file("mmproj")) {
        (Some(g), Some(p)) => Some(voice::ears_cmd(cfg, &b.machine, &g, &p, cpus())),
        _ => None,
    };
    let (home, m) = (b.home.clone(), b.machine.clone());
    let gaming = Box::new(move || config::load(&home, &m).get("session").and_then(Value::as_str) == Some("light"));
    let limit = b.voices.ears_load_limit.unwrap_or(ears::LOAD_LIMIT);
    let h = Hearing { cmd, model, port: voice::ears_port(cfg), load_limit: limit, gaming };
    b.voices.watch();
    b.voices.ears.hear(b.outside.as_ref(), b.fetch.as_ref(), h, wav, language, cfg).map(|t| voice::clean(&t))
}

fn cpus() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

// ---------------------------------------------------------------- Talk with Bob through xAI

/// secret-box.js keyValue(XAI_API_KEY): the environment's key, else the one saved in Settings, opened; trimmed.
fn xai_key(b: &Brain) -> String {
    let env = secret_box::env_key(&b.home.data_dir, &b.machine, voice::XAI_KEY).unwrap_or_default();
    let k = if env.is_empty() { secret_box::saved_key(&b.home.data_dir, &b.locked_box(), voice::XAI_KEY) } else { env };
    js::trim(&k).to_string()
}

/// talk.js talkWay with the key itself: Some(key) when xAI hears and speaks for the talk now.
pub fn xai_way(b: &Brain, cfg: &Value) -> Option<String> {
    if voice::clean_cloud(cfg.get("talkCloud")) != "xai" {
        return None;
    }
    Some(xai_key(b)).filter(|k| !k.is_empty())
}

fn language(cfg: &Value) -> String {
    Some(js::string_or_empty(cfg.get("language"))).filter(|l| !l.is_empty() && js::truthy(cfg.get("language"))).unwrap_or_else(|| "en".into())
}

/// talk.js xaiHear: the words xAI heard (trimmed, not cleaned, as Node).
pub fn xai_hear(b: &Brain, cfg: &Value, key: &str, wav: &[u8]) -> Result<String, String> {
    let (status, bytes) = send(b.fetch.as_ref(), &voice::xai_hear(wav, key, &language(cfg)), wav)?;
    if !ok(status) {
        return Err(format!("xAI hearing said {status}"));
    }
    let j = parse(&bytes)?;
    let said = j.get("text").filter(|v| js::truthy(Some(v)));
    Ok(js::trim(&said.map(|v| js::string(Some(v))).unwrap_or_default()).to_string())
}

/// talk.js xaiSay: xAI's voice reading the words, as a WAV.
pub fn xai_say(b: &Brain, cfg: &Value, key: &str, text: &str) -> Result<Vec<u8>, String> {
    let ask = voice::xai_say(text, key, cfg.get("talkCloudVoice"), &language(cfg))?;
    let (status, bytes) = send(b.fetch.as_ref(), &ask, &[])?;
    if !ok(status) {
        return Err(format!("xAI voice said {status}"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::{Opened, Outside, WebReply};
    use crate::runner::{Kid, Ran};
    use crate::{Home, Machine};
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[test]
    fn a_form_is_written_as_undici_writes_it() {
        let form = vec![("language".to_string(), "en".to_string()), ("file".to_string(), "speech.wav;audio/wav;4".to_string())];
        let (kind, body) = multipart(&form, b"RIFF");
        let boundary = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
        let want = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\nen\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF\r\n--{boundary}--\r\n");
        assert_eq!(String::from_utf8(body).unwrap(), want);
    }

    /// One request the fake web saw: method, address, headers and body.
    type Asked = (String, String, Vec<(String, String)>, Vec<u8>);

    /// A fake web: `answer` gives each request's status and body, or Err when nothing answers.
    struct Web {
        asked: Mutex<Vec<Asked>>,
        answer: fn(&str, &[u8]) -> Result<(u16, Vec<u8>), String>,
    }
    impl Fetch for Web {
        fn open(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String> {
            self.send_web(method, url, headers, &[], cut)
        }
        fn send_web(&self, method: &str, url: &str, headers: &[(String, String)], body: &[u8], _cut: &Arc<Cut>) -> Result<Opened, String> {
            self.asked.lock().unwrap().push((method.into(), url.into(), headers.to_vec(), body.to_vec()));
            let (status, bytes) = (self.answer)(url, body)?;
            Ok(Opened { status, headers: vec![], body: Box::new(std::io::Cursor::new(bytes)) })
        }
    }
    fn web(answer: fn(&str, &[u8]) -> Result<(u16, Vec<u8>), String>) -> Arc<Web> {
        Arc::new(Web { asked: Mutex::new(vec![]), answer })
    }

    /// A fake ears program: running until stopped, or ended at once with code 1 when `dies`.
    struct Ear {
        dies: bool,
        stopped: Arc<Mutex<usize>>,
        ended: Option<Option<i32>>,
    }
    impl Kid for Ear {
        fn send(&mut self, _t: &str) -> bool {
            true
        }
        fn line(&mut self, _w: Duration) -> Option<String> {
            None
        }
        fn ended(&mut self) -> Option<Option<i32>> {
            if self.dies {
                return Some(Some(1));
            }
            self.ended
        }
        fn err(&self) -> String {
            String::new()
        }
        fn log(&self) -> String {
            "loading model\nerror: out of memory".into()
        }
        fn pid(&self) -> u32 {
            1
        }
        fn stop(&mut self) {
            *self.stopped.lock().unwrap() += 1;
            self.ended = Some(None);
        }
    }

    /// The computer: programs started (Piper for Bob's own voice, the ears kept).
    struct Pc {
        kept: Mutex<Vec<(String, Vec<String>, BTreeMap<String, String>)>>,
        stopped: Arc<Mutex<usize>>,
        dies: bool,
    }
    impl Outside for Pc {
        fn run(&self, _f: &str, _a: &[String], _t: Duration) -> Option<String> {
            None
        }
        fn get(&self, _u: &str, _h: &[(String, String)]) -> Result<WebReply, String> {
            Err("no web in tests".into())
        }
        fn start(&self, _exe: &str, args: &[String], _env: &BTreeMap<String, String>, _input: &[u8], _t: Duration) -> Result<Ran, String> {
            let i = args.iter().position(|a| a == "--output_file").unwrap();
            std::fs::write(&args[i + 1], b"RIFF own voice").unwrap();
            Ok(Ran { code: Some(0), ..Default::default() })
        }
        fn keep(&self, exe: &str, args: &[String], env: &BTreeMap<String, String>) -> Result<Box<dyn Kid>, String> {
            if exe.contains("missing") {
                return Err(format!("spawn {exe} ENOENT"));
            }
            self.kept.lock().unwrap().push((exe.into(), args.to_vec(), env.clone()));
            Ok(Box::new(Ear { dies: self.dies, stopped: self.stopped.clone(), ended: None }))
        }
    }
    fn pc(dies: bool) -> Arc<Pc> {
        Arc::new(Pc { kept: Mutex::new(vec![]), stopped: Arc::new(Mutex::new(0)), dies })
    }

    /// A home whose config.json holds `settings` ("<R>/" standing for its folder), with made-up voice, hearing and
    /// engine files.
    fn brain(tag: &str, settings: Value, outside: Arc<Pc>, fetch: Arc<Web>) -> (Brain, PathBuf) {
        let root = std::env::temp_dir().join(format!("ls-voice-talk-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        std::fs::create_dir_all(home.join("inn").join("bob")).unwrap();
        std::fs::create_dir_all(root.join("tmp")).unwrap();
        std::fs::create_dir_all(root.join("models").join("chat")).unwrap();
        for f in ["voice.onnx", "voice.onnx.json", "piper.bin", "models/chat/gemma-4-E4B-it-Q4_0.gguf", "models/chat/mmproj-gemma-4-E4B-it-Q8_0.gguf"] {
            std::fs::write(root.join(f), b"made-up").unwrap();
        }
        fn fill(v: &mut Value, root: &Path) {
            match v {
                Value::String(s) if s.starts_with("<R>/") => *s = js::ps(&root.join(&s[4..])),
                Value::Object(o) => o.values_mut().for_each(|x| fill(x, root)),
                _ => {}
            }
        }
        let mut s = settings;
        fill(&mut s, &root);
        std::fs::write(root.join("config.json"), s.to_string()).unwrap();
        let h = Home::from_env(&|k| match k {
            "BOB_CONFIG" => Some(js::ps(&root.join("config.json"))),
            "BOB_AGENT_DIR" => Some(js::ps(&home)),
            _ => None,
        })
        .unwrap();
        let mut m = Machine::test();
        m.platform = "linux".into();
        m.env.insert("TMPDIR".into(), js::ps(&root.join("tmp")));
        let mut b = Brain::with_machine(h, m);
        b.outside = outside;
        b.fetch = fetch;
        let mut w = crate::voice_run::Workers::default();
        w.ears_load_limit = Some(Duration::from_millis(200));
        b.voices = Arc::new(w);
        (b, root)
    }

    fn piper() -> Value {
        json!({ "tts": { "provider": "piper", "exe": "<R>/piper.bin", "model": "<R>/voice.onnx" }, "lockSecrets": false })
    }

    fn header<'a>(r: &'a Reply, k: &str) -> Option<&'a str> {
        r.raw.as_ref().and_then(|x| x.headers.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()))
    }

    #[test]
    fn talk_switches_are_saved_cleaned_and_xai_shows_its_card_first() {
        let (b, root) = brain("switches", piper(), pc(false), web(|_, _| Err("offline".into())));
        let r = post_talk(&b, &Call::post("/api/talk", json!({ "talkWithBob": true, "talkCloudVoice": "nobody", "talkCloud": "bogus" })));
        assert_eq!(r.status, 200);
        assert_eq!((r.body["talkWithBob"].clone(), r.body["talkCloud"].clone(), r.body["talkCloudVoice"].clone(), r.body["talkWay"].clone()), (json!(true), json!("off"), json!("eve"), json!("own")));
        let r = post_talk(&b, &Call::post("/api/talk", json!({ "talkCloud": "xai" })));
        assert_eq!((r.status, r.body["privacy"][0]["id"].as_str()), (428, Some("talk-cloud")));
        assert_eq!(b.cfg()["talkCloud"], json!("off"), "nothing changes before the card is confirmed");
        let c = Call { privacy_ok: "talk-cloud".into(), ..Call::post("/api/talk", json!({ "talkCloud": "xai", "talkCloudVoice": "ara" })) };
        let r = post_talk(&b, &c);
        assert_eq!((r.status, r.body["talkCloud"].as_str(), r.body["talkCloudVoice"].as_str(), r.body["talkWay"].as_str()), (200, Some("xai"), Some("ara"), Some("own")));
        // Already on: no card again.
        assert_eq!(post_talk(&b, &Call::post("/api/talk", json!({ "talkCloud": "xai" }))).status, 200);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_xai_key_is_saved_only_here_and_forgotten() {
        let (b, root) = brain("key", piper(), pc(false), web(|_, _| Err("offline".into())));
        let away = Call { local: false, ..Call::post("/api/talk", json!({ "xaiKey": "xai-made-up" })) };
        let r = post_talk(&b, &away);
        assert_eq!((r.status, r.body["error"].as_str()), (403, Some("The xAI key can only be saved on this computer.")));
        let r = post_talk(&b, &Call::post("/api/talk", json!({ "xaiKey": "  xai-made-up " })));
        assert_eq!((r.status, r.body["talkKeyFound"].as_bool()), (200, Some(true)));
        assert!(!r.body.to_string().contains("xai-made-up"), "the key itself never comes back");
        assert_eq!(secret_box::load_keys(&b.home.data_dir)["XAI_API_KEY"], json!("xai-made-up"));
        let r = post_talk(&b, &Call::post("/api/talk", json!({ "forgetXaiKey": true })));
        assert_eq!(r.body["talkKeyFound"], json!(false));
        // Locked secrets on with no box here: refused, nothing written plain.
        let (b, root2) = brain("key-locked", json!({}), pc(false), web(|_, _| Err("offline".into())));
        let r = post_talk(&b, &Call::post("/api/talk", json!({ "xaiKey": "xai-made-up" })));
        assert_eq!(r.status, 409);
        assert!(!b.home.data_dir.join("keys.json").exists());
        for d in [root, root2] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn samples_made_here_are_forgotten_only_from_here() {
        let (b, root) = brain("clear", piper(), pc(false), web(|_, _| Err("offline".into())));
        let dir = voice::cache_dir(&b.cfg());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("kokoro-am_onyx.wav"), b"x").unwrap();
        let away = Call { local: false, ..Call::post("/api/voice/samples/clear", json!({})) };
        assert_eq!(post_samples_clear(&b, &away).status, 403);
        assert!(dir.exists());
        let r = post_samples_clear(&b, &Call::post("/api/voice/samples/clear", json!({})));
        assert_eq!((r.status, r.body.clone()), (200, json!({ "ok": true })));
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn talk_through_xai_and_bobs_own_way_when_it_fails() {
        let mut s = piper();
        s["talkCloud"] = json!("xai");
        s["talkCloudVoice"] = json!("rex");
        let answer: fn(&str, &[u8]) -> Result<(u16, Vec<u8>), String> = |url, _| match url {
            voice::XAI_STT => Ok((200, br#"{"text":"  hello from xai "}"#.to_vec())),
            _ => Ok((200, b"RIFF xai voice".to_vec())),
        };
        let w = web(answer);
        let (mut b, root) = brain("xai", s.clone(), pc(false), w.clone());
        b.machine.env.insert("XAI_API_KEY".into(), "xai-env-key".into());
        let r = crate::voice_run::post_talk_hear(&b, &Call::post_raw("/api/talk/hear", "audio/wav", b"RIFF talk".to_vec()));
        assert_eq!(r.body, json!({ "text": "hello from xai", "way": "xai", "fellBack": false }));
        let r = crate::voice_run::post_talk_say(&b, &Call::post("/api/talk/say", json!({ "text": "Hi there" })));
        assert_eq!((r.body_bytes(), header(&r, "x-bob-way"), header(&r, "x-bob-fell-back")), (b"RIFF xai voice".to_vec(), Some("xai"), None));
        let asked = w.asked.lock().unwrap().clone();
        assert!(asked.iter().all(|(_, _, h, _)| h.contains(&("authorization".into(), "Bearer xai-env-key".into()))));
        let said: Value = serde_json::from_slice(&asked[1].3).unwrap();
        assert_eq!(said, json!({ "text": "Hi there", "voice_id": "rex", "language": "en", "output_format": { "codec": "wav", "sample_rate": 24000 } }));
        let form = String::from_utf8_lossy(&asked[0].3);
        assert!(form.find("name=\"language\"").unwrap() < form.find("name=\"file\"").unwrap() && form.contains("RIFF talk"), "the file goes last, as xAI wants");
        // xAI says no: Bob's own voice carries on and says so.
        let (mut b, root2) = brain("xai-down", s, pc(false), web(|_, _| Ok((401, b"bad key".to_vec()))));
        b.machine.env.insert("XAI_API_KEY".into(), "xai-env-key".into());
        let r = crate::voice_run::post_talk_say(&b, &Call::post("/api/talk/say", json!({ "text": "Hi" })));
        assert_eq!((r.body_bytes(), header(&r, "x-bob-way"), header(&r, "x-bob-fell-back")), (b"RIFF own voice".to_vec(), Some("own"), Some("1")));
        assert_eq!(xai_hear(&b, &b.cfg(), "k", b"x"), Err("xAI hearing said 401".into()));
        for d in [root, root2] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn ollama_and_an_address_in_config_hear_by_the_web() {
        let s = json!({ "useOllama": true, "ollama": { "url": "http://127.0.0.1:11434" }, "stt": { "provider": "ollama" } });
        let w = web(|_, _| Ok((200, br#"{"message":{"content":"\"Hello there.\""}}"#.to_vec())));
        let (b, root) = brain("ollama", s, pc(false), w.clone());
        let r = crate::voice_run::post_transcribe(&b, &Call::post_raw("/api/transcribe", "audio/wav", b"RIFF".to_vec()));
        assert_eq!((r.status, r.body.clone()), (200, json!({ "text": "Hello there." })));
        let sent: Value = serde_json::from_slice(&w.asked.lock().unwrap()[0].3).unwrap();
        assert_eq!(sent["messages"][0]["images"], json!(["UklGRg=="]));
        let s = json!({ "stt": { "provider": "http", "url": "https://speech.example/v1/audio/transcriptions", "apiKey": "sk-made-up" } });
        let (b, root2) = brain("http", s, pc(false), web(|_, _| Ok((500, b"server down".to_vec()))));
        let r = crate::voice_run::post_transcribe(&b, &Call::post_raw("/api/transcribe", "audio/wav", b"RIFF".to_vec()));
        assert_eq!((r.status, r.body["error"].as_str()), (502, Some("Speech service returned 500: server down")));
        for d in [root, root2] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    fn ears_home() -> Value {
        json!({ "bobModelsDir": "<R>/models", "llamacpp": { "port": 8091, "exe": "<R>/llama-server" }, "stt": { "provider": "brainengine", "threads": 2 } })
    }

    #[test]
    fn bobs_own_ears_start_once_hear_and_stop_when_quiet() {
        let w = web(|url, _| match url {
            u if u.ends_with("/health") => Ok((200, b"{}".to_vec())),
            _ => Ok((200, br#"{"choices":[{"message":{"content":" Hello there. "}}]}"#.to_vec())),
        });
        let p = pc(false);
        let (b, root) = brain("ears", ears_home(), p.clone(), w.clone());
        for _ in 0..2 {
            let r = crate::voice_run::post_transcribe(&b, &Call::post_raw("/api/transcribe", "audio/wav", b"RIFF".to_vec()));
            assert_eq!((r.status, r.body.clone()), (200, json!({ "text": "Hello there." })));
        }
        let kept = p.kept.lock().unwrap().clone();
        assert_eq!(kept.len(), 1, "started once, kept between hearings");
        let (exe, args, env) = &kept[0];
        assert_eq!(exe, &js::ps(&root.join("llama-server")));
        assert!(args.windows(2).any(|a| a == ["--port", "8094"]) && args.contains(&"--no-mmproj-offload".to_string()));
        assert_eq!(env.get("CUDA_VISIBLE_DEVICES").map(String::as_str), Some("-1"));
        let asked = w.asked.lock().unwrap().clone();
        let hear = asked.iter().find(|a| a.1 == "http://127.0.0.1:8094/v1/chat/completions").unwrap();
        let sent: Value = serde_json::from_slice(&hear.3).unwrap();
        assert_eq!(sent["messages"][0]["content"][1]["input_audio"], json!({ "data": "UklGRg==", "format": "wav" }));
        assert!(!b.voices.ears.tidy(Duration::from_secs(600)), "just used: kept");
        assert!(b.voices.ears.tidy(Duration::ZERO), "quiet: stopped");
        assert_eq!(*p.stopped.lock().unwrap(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ears_that_fail_say_why_in_nodes_words() {
        // No brain that hears here.
        let mut s = ears_home();
        s["bobModelsDir"] = json!("<R>/nothing");
        let (b, root) = brain("ears-none", s, pc(false), web(|_, _| Ok((200, b"{}".to_vec()))));
        let r = crate::voice_run::post_transcribe(&b, &Call::post_raw("/api/transcribe", "audio/wav", b"RIFF".to_vec()));
        assert_eq!((r.status, r.body["error"].as_str()), (502, Some(voice::NO_EARS)));
        // The program ends while loading.
        let (b, root2) = brain("ears-die", ears_home(), pc(true), web(|_, _| Err("refused".into())));
        let r = crate::voice_run::post_transcribe(&b, &Call::post_raw("/api/transcribe", "audio/wav", b"RIFF".to_vec()));
        assert_eq!(r.body["error"].as_str(), Some("Built-in speech recognition stopped while loading (code 1). loading model\nerror: out of memory"));
        // It never answers /health.
        let p = pc(false);
        let (b, root3) = brain("ears-slow", ears_home(), p.clone(), web(|_, _| Err("refused".into())));
        let r = crate::voice_run::post_transcribe(&b, &Call::post_raw("/api/transcribe", "audio/wav", b"RIFF".to_vec()));
        assert_eq!(r.body["error"].as_str(), Some("Built-in speech recognition took too long to load."));
        assert_eq!((*p.stopped.lock().unwrap(), b.voices.ears.running()), (1, false));
        // The engine says no.
        let w = web(|url, _| if url.ends_with("/health") { Ok((200, vec![])) } else { Ok((500, b"bad audio".to_vec())) });
        let (b, root4) = brain("ears-500", ears_home(), pc(false), w);
        let r = crate::voice_run::post_transcribe(&b, &Call::post_raw("/api/transcribe", "audio/wav", b"RIFF".to_vec()));
        assert_eq!(r.body["error"].as_str(), Some("Couldn't transcribe that (the engine returned 500: bad audio)"));
        // Gaming mode: not listening.
        let mut s = ears_home();
        s["session"] = json!("light");
        let (b, root5) = brain("ears-game", s, pc(false), web(|_, _| Ok((200, vec![]))));
        let r = crate::voice_run::post_transcribe(&b, &Call::post_raw("/api/transcribe", "audio/wav", b"RIFF".to_vec()));
        assert_eq!(r.body["error"].as_str(), Some(voice::PAUSED_IN_GAMING));
        for d in [root, root2, root3, root4, root5] {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}
