//! What a few chat tools need from the app itself rather than from a turn: the topics and forgetting one, hearing a
//! recording, and the picture text reader. The app gives its own (`Own`); tests pass a fake.

use super::Env;
use crate::js;
use crate::outside::Cut;
use crate::voice::Cmd;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

pub trait BrainDoor: Send + Sync {
    /// The chat topics as saved.
    fn topics(&self) -> Vec<Value>;
    /// What forgetting this topic would take (housekeeping.rs forget_preview).
    fn forget_preview(&self, id: &str, all: bool) -> Result<Value, String>;
    fn forget(&self, id: &str, all: bool) -> Result<Value, String>;
    /// One WAV to its words, with the Hearing you model.
    fn hear(&self, wav: &[u8]) -> Result<String, String>;
    /// One picture to the reader's words, with the reader's name.
    fn read_picture(&self, env: &Env, file: &Path, table: bool, cut: &Arc<Cut>) -> Result<(String, String), String>;
}

/// The app's own.
pub struct Own(pub crate::Brain);

impl BrainDoor for Own {
    fn topics(&self) -> Vec<Value> {
        crate::chat_writes::load_topics(&self.0).0
    }
    fn forget_preview(&self, id: &str, all: bool) -> Result<Value, String> {
        crate::housekeeping::forget_preview(&self.0, id, all)
    }
    fn forget(&self, id: &str, all: bool) -> Result<Value, String> {
        crate::housekeeping::forget(&self.0, id, all, false)
    }
    fn hear(&self, wav: &[u8]) -> Result<String, String> {
        crate::voice_run::transcribe(&self.0, &self.0.cfg(), wav).map_err(|crate::voice_run::NotHeard::Failed(e)| e)
    }
    fn read_picture(&self, env: &Env, file: &Path, table: bool, cut: &Arc<Cut>) -> Result<(String, String), String> {
        read_picture(&self.0, &env.cfg, file, table, cut)
    }
}

/// The best reader model on this computer, started when it isn't up, then asked.
fn read_picture(b: &crate::Brain, cfg: &Value, file: &Path, table: bool, cut: &Arc<Cut>) -> Result<(String, String), String> {
    use super::picture_text::{mime, NO_READER, READERS};
    use crate::engine::reader;
    let none = serde_json::Map::new();
    let map = cfg.as_object().unwrap_or(&none);
    let here = |id: &str| {
        let f = crate::config::catalog_file_for(map, id)?;
        let path = |k: &str| f.get(k).and_then(Value::as_str).filter(|p| Path::new(p).exists()).map(String::from);
        Some((path("gguf")?, path("mmproj")?))
    };
    let (r, (gguf, mmproj)) = READERS.iter().find_map(|r| here(r.id).map(|f| (r, f))).ok_or(NO_READER)?;
    let m = &b.machine;
    let lc = &cfg["llamacpp"];
    let given = |k: &str| lc.get(k).filter(|v| js::truthy(Some(v))).map(|v| js::number(Some(v)));
    let port = js::num_text(given("readPort").unwrap_or_else(|| given("port").unwrap_or(8091.0) + 4.0));
    let cpus = std::thread::available_parallelism().map_or(4, |n| n.get());
    // The same program, environment and hidden card as speech recognition; only the arguments differ.
    let ears = crate::voice::ears_cmd(cfg, m, &gguf, &mmproj, cpus);
    let mut args: Vec<String> = lc.get("preArgs").and_then(Value::as_array).into_iter().flatten().map(|v| js::string(Some(v))).collect();
    args.extend(reader::args(&gguf, &mmproj, &port, reader::threads(cpus)));
    let mut env: BTreeMap<String, String> = m.env.clone();
    env.extend(ears.env);
    let size = |p: &str| std::fs::metadata(p).map_or(0, |m| m.len());
    let need = (size(&gguf) + size(&mmproj)) as f64 * 1.2 + 512.0 * 1024.0 * 1024.0;
    let room = || match (m.free_mem)() {
        Some(free) if (free as f64) < need => Err(format!(
            "Not enough free memory for the picture text reader right now (about {:.1} GB needed, {:.1} GB free). Nothing was read; say so in one line, and that closing big programs, or asking again when a job ends, helps.",
            need / 1e9,
            free as f64 / 1e9
        )),
        _ => Ok(()),
    };
    let (home, machine) = (b.home.clone(), m.clone());
    let gaming = Box::new(move || crate::config::load(&home, &machine).get("session").and_then(Value::as_str) == Some("light"));
    let sent = reader::body(&std::fs::read(file).map_err(|e| e.to_string())?, mime(file), if table { "Table Recognition:" } else { r.text_prompt });
    let job = reader::Job { cmd: Cmd { exe: ears.exe, args, env, stdin: String::new() }, model: r.id, port, gaming, room: &room };
    b.voices.watch();
    b.voices.reader.read(b.outside.as_ref(), b.fetch.as_ref(), job, &sent, cut).map(|t| (t, r.name.to_string()))
}

/// A made-up brain for the tools' own tests.
#[cfg(test)]
pub mod fake {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;

    #[derive(Default)]
    pub struct Door {
        pub topics: Vec<Value>,
        /// What the reader finds in a picture.
        pub picture: String,
        pub asked: Mutex<Vec<String>>,
    }

    impl BrainDoor for Door {
        fn topics(&self) -> Vec<Value> {
            self.topics.clone()
        }
        fn forget_preview(&self, _: &str, _: bool) -> Result<Value, String> {
            Ok(json!({ "messages": 1, "chats": [{ "sample": ["Green or grey?"] }], "memory": ["a line"] }))
        }
        fn forget(&self, id: &str, all: bool) -> Result<Value, String> {
            self.asked.lock().unwrap().push(format!("forget {id} {all}"));
            Ok(json!({ "messages": 1, "keptNote": !all }))
        }
        fn hear(&self, wav: &[u8]) -> Result<String, String> {
            let n = self.asked.lock().unwrap().len();
            self.asked.lock().unwrap().push(format!("hear {}", wav.len()));
            Ok(format!(" Piece {n}. "))
        }
        fn read_picture(&self, _: &Env, file: &Path, table: bool, _: &Arc<Cut>) -> Result<(String, String), String> {
            self.asked.lock().unwrap().push(format!("read {} {table}", file.file_name().unwrap().to_string_lossy()));
            Ok((self.picture.clone(), "GLM-OCR".into()))
        }
    }
}
