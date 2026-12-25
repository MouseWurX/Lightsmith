//! The equation reader (equation_reader.rs) inside the app: while a knowledge pack is built, PDFs read on that thread
//! have their marked equations read by GLM-OCR and PaddleOCR-VL, when both are on this computer. Lamplight runs them
//! through the engine launcher (engine/reader.rs), one at a time, on the graphics card when it is free and has room,
//! else on the processor. Nothing leaves the computer.
//!
//! What each model said about each picture is kept in the library folder (`equations-read.jsonl`), so a build that was
//! stopped, or a pack built again, doesn't ask twice.

use crate::engine::{reader, server};
use crate::equation_reader::{self, Tally};
use crate::js;
use crate::outside::Cut;
use crate::voice::Cmd;
use crate::Brain;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The two models, in the order they read.
pub const MODELS: [(&str, &str); 2] = [("glm-ocr", "GLM-OCR"), ("paddleocr-vl-1.6", "PaddleOCR-VL 1.6")];

/// One pack being built on this thread.
struct Building {
    brain: Brain,
    pack: String,
    lib: PathBuf,
    all: Tally,
    /// Why the models stopped, once: the rest of this build keeps its marks.
    stopped: Option<String>,
}

thread_local! {
    static NOW: RefCell<Option<Building>> = const { RefCell::new(None) };
}

/// Runs `build` with the equation reader on for the PDFs it reads, and says in one line how the equations went (blank
/// when there were none).
pub fn during<T>(b: &Brain, pack: &str, build: impl FnOnce() -> T) -> (T, String) {
    let lib = crate::library::dir(&b.home);
    NOW.with(|n| *n.borrow_mut() = Some(Building { brain: b.twin(), pack: pack.into(), lib, all: Tally::default(), stopped: None }));
    // Taken back even if the build fails badly.
    struct Off;
    impl Drop for Off {
        fn drop(&mut self) {
            NOW.with(|n| n.borrow_mut().take());
        }
    }
    let off = Off;
    let out = build();
    let line = NOW.with(|n| n.borrow().as_ref().map_or(String::new(), |x| told(&x.all, x.stopped.as_deref(), x.brain.cfg_has_both())));
    drop(off);
    // The reader gives its memory back at once: what comes next may be a large model.
    b.voices.reader.tidy(std::time::Duration::ZERO);
    (out, line)
}

/// How the equations of a build went, for the Library page.
fn told(t: &Tally, stopped: Option<&str>, both: bool) -> String {
    if t.marked == 0 {
        return String::new();
    }
    let left = t.marked - t.read;
    if let Some(why) = stopped {
        return format!("Equations read by two models: {}. Still marked as unreadable: {left}. The models stopped early: {why}", t.read);
    }
    if !both {
        return format!("Equations marked as unreadable: {left}. With GLM-OCR and PaddleOCR-VL 1.6 from the Models page, more of them can be read: build the pack again once both are downloaded.");
    }
    format!("Equations read by two models that agreed with each other and with the PDF: {}. Still marked as unreadable: {left}.", t.read)
}

/// A PDF's text for the knowledge library, with its equations read where that is on and possible.
pub fn pdf_text(bytes: &[u8]) -> Result<String, String> {
    // Taken out while it works, so nothing holds the slot during hours of reading.
    let Some(mut now) = NOW.with(|n| n.borrow_mut().take()) else { return crate::pdf_layout::pdf_text(bytes) };
    let out = read(&mut now, bytes);
    NOW.with(|n| *n.borrow_mut() = Some(now));
    out
}

fn read(now: &mut Building, bytes: &[u8]) -> Result<String, String> {
    let cfg = now.brain.cfg();
    let files: Vec<(String, String)> = MODELS.iter().filter_map(|(id, _)| here(&cfg, id)).collect();
    let mut marked = 0;
    let plain = |marked: &mut usize| {
        crate::pdf_layout::pdf_text_with(bytes, &mut |_| {
            *marked += 1;
            None
        })
    };
    if files.len() < MODELS.len() || now.stopped.is_some() {
        let t = plain(&mut marked);
        now.all.marked += marked;
        return t;
    }
    let seen = RefCell::new(Seen::open(&now.lib));
    let (brain, pack) = (&now.brain, &now.pack);
    let mut ask = |k: usize, picture: &[u8]| -> Result<String, String> {
        let key = format!("{} {}", MODELS[k].0, crate::hash::sha256_hex(picture));
        if let Some(t) = seen.borrow().said.get(&key) {
            return Ok(t.clone());
        }
        let t = ask(brain, &cfg, MODELS[k].0, &files[k], picture)?;
        seen.borrow_mut().keep(key, &t);
        Ok(t)
    };
    let ask = RefCell::new(&mut ask);
    let r = equation_reader::read(bytes, &mut |p| (ask.borrow_mut())(0, p), &mut |p| (ask.borrow_mut())(1, p), &mut |round, n, of| {
        if n % 5 == 0 {
            crate::library_get::say(pack, "busy", &format!("Reading equations with {}: {} of {of}", MODELS[round - 1].1, n + 1));
        }
    });
    match r {
        Ok((t, tally)) => {
            now.all.marked += tally.marked;
            now.all.read += tally.read;
            tally.left.iter().for_each(|(k, n)| *now.all.left.entry(*k).or_default() += n);
            Ok(t)
        }
        Err(why) => {
            // The PDF itself may be what can't be read; if it can, it is kept with its marks.
            let t = plain(&mut marked)?;
            now.all.marked += marked;
            now.stopped = Some(why);
            Ok(t)
        }
    }
}

/// A model's two files, when both are on this computer.
fn here(cfg: &Value, id: &str) -> Option<(String, String)> {
    let f = crate::config::catalog_file_for(cfg.as_object()?, id)?;
    let path = |k: &str| f.get(k).and_then(Value::as_str).filter(|p| Path::new(p).exists()).map(String::from);
    Some((path("gguf")?, path("mmproj")?))
}

impl Brain {
    fn cfg_has_both(&self) -> bool {
        let cfg = self.cfg();
        MODELS.iter().all(|(id, _)| here(&cfg, id).is_some())
    }
}

/// Whether a small reader goes on the graphics card: not while a game or another job has it, and only with room to
/// spare for whatever is loaded there already.
fn on_card(cfg: &Value, bytes: u64, card: Option<(f64, f64)>) -> bool {
    let need = bytes as f64 / 1048576.0 * 1.2 + 1024.0 + server::CARD_MIN_FREE_MB;
    cfg["session"] != "light" && cfg["llamacpp"]["besideOnCard"] != json!(false) && card.is_some_and(|(busy, free)| busy < server::CARD_BUSY_PCT && free >= need)
}

/// One picture of an equation to one model's words.
fn ask(b: &Brain, cfg: &Value, id: &'static str, (gguf, mmproj): &(String, String), picture: &[u8]) -> Result<String, String> {
    let m = &b.machine;
    let lc = &cfg["llamacpp"];
    let size = |p: &str| std::fs::metadata(p).map_or(0, |m| m.len());
    let bytes = size(gguf) + size(mmproj);
    let up = b.voices.reader.model();
    let names = [id.to_string(), format!("{id} on the graphics card")];
    // Asked only when it has to start: once up it stays where it is.
    let card = match &up {
        Some(n) if *n == names[0] => false,
        Some(n) if *n == names[1] => true,
        // The other reader is about to make way, and is what keeps the card busy.
        Some(n) if n.ends_with("on the graphics card") => true,
        _ => on_card(cfg, bytes, server::read_card_now()),
    };
    let given = |k: &str| lc.get(k).filter(|v| js::truthy(Some(v))).map(|v| js::number(Some(v)));
    let port = js::num_text(given("readPort").unwrap_or_else(|| given("port").unwrap_or(8091.0) + 4.0));
    let cpus = std::thread::available_parallelism().map_or(4, |n| n.get());
    let ears = crate::voice::ears_cmd(cfg, m, gguf, mmproj, cpus);
    let mut args: Vec<String> = lc.get("preArgs").and_then(Value::as_array).into_iter().flatten().map(|v| js::string(Some(v))).collect();
    args.extend(if card { reader::card_args(gguf, mmproj, &port) } else { reader::args(gguf, mmproj, &port, reader::threads(cpus)) });
    let mut env: BTreeMap<String, String> = m.env.clone();
    env.extend(ears.env);
    if card {
        // What hides the card from speech recognition.
        env.remove("CUDA_VISIBLE_DEVICES");
        env.extend(m.env.get("CUDA_VISIBLE_DEVICES").map(|v| ("CUDA_VISIBLE_DEVICES".to_string(), v.clone())));
    }
    let need = if card { 1024.0 * 1024.0 * 1024.0 } else { bytes as f64 * 1.2 + 512.0 * 1024.0 * 1024.0 };
    let room = || match (m.free_mem)() {
        Some(free) if (free as f64) < need => Err(format!("not enough free memory (about {:.1} GB needed, {:.1} GB free).", need / 1e9, free as f64 / 1e9)),
        _ => Ok(()),
    };
    let (home, machine) = (b.home.clone(), m.clone());
    let gaming = Box::new(move || crate::config::load(&home, &machine).get("session").and_then(Value::as_str) == Some("light"));
    let sent = reader::body(picture, "image/png", equation_reader::PROMPT);
    let job = reader::Job { cmd: Cmd { exe: ears.exe, args, env, stdin: String::new() }, model: &names[usize::from(card)], port, gaming, room: &room };
    b.voices.watch();
    b.voices.reader.read(b.outside.as_ref(), b.fetch.as_ref(), job, &sent, &Arc::<Cut>::clone(&Cut::new()))
}

/// What the models said before, by model and picture.
struct Seen {
    file: PathBuf,
    said: HashMap<String, String>,
}

impl Seen {
    fn open(lib: &Path) -> Seen {
        let file = lib.join("equations-read.jsonl");
        let said = std::fs::read_to_string(&file)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter_map(|v| Some((v["key"].as_str()?.to_string(), v["said"].as_str()?.to_string())))
            .collect();
        Seen { file, said }
    }
    fn keep(&mut self, key: String, said: &str) {
        let line = format!("{}\n", json!({ "key": key, "said": said }));
        // Only a saving of time: a full drive is not a reason to stop.
        let _ = std::fs::create_dir_all(self.file.parent().unwrap_or(Path::new(".")));
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(&self.file).and_then(|mut f| f.write_all(line.as_bytes()));
        self.said.insert(key, said.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_takes_the_card_only_when_it_is_free_and_has_room() {
        let gb = 1024.0;
        let cfg = json!({});
        assert!(on_card(&cfg, 1_800_000_000, Some((3.0, 12.0 * gb))));
        assert!(!on_card(&cfg, 1_800_000_000, Some((3.0, 3.0 * gb))));
        assert!(!on_card(&cfg, 1_800_000_000, Some((95.0, 12.0 * gb))));
        assert!(!on_card(&cfg, 1_800_000_000, None));
        assert!(!on_card(&json!({ "session": "light" }), 1_800_000_000, Some((3.0, 12.0 * gb))));
    }

    #[test]
    fn what_was_read_once_is_kept() {
        let d = std::env::temp_dir().join(format!("ls-equations-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        Seen::open(&d).keep("glm-ocr ab".into(), "x^2\n\\frac{1}{2}");
        let s = Seen::open(&d);
        assert_eq!(s.said.get("glm-ocr ab").map(String::as_str), Some("x^2\n\\frac{1}{2}"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_line_says_what_is_left_and_what_would_help() {
        let t = Tally { marked: 10, read: 6, ..Default::default() };
        assert_eq!(told(&Tally::default(), None, true), "");
        assert!(told(&t, None, true).contains("with the PDF: 6.") && told(&t, None, true).contains("unreadable: 4."));
        assert!(told(&Tally { marked: 4, ..Default::default() }, None, false).contains("Models page"));
        assert!(told(&t, Some("no room"), true).ends_with("no room"));
    }
}
