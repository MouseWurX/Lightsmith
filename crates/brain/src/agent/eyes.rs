//! eyes.js: a look by eye. The vision model picked for "Seeing pictures" (cfg.models.eyes) looks at a picture of the
//! screen and answers one question about it. Used by the Apps Hand (app_look's ask, app_act's expect) and the Browser
//! Hand (browser_read's ask, browser_act's expect). Setting: hands.eyesCheck ("Visual check", on).
//!
//! The model call itself is the chat's (live.rs tool_now passes a `Look`), so the picture goes to the same engine and
//! the vision model loads the way any other brain does.

use crate::js;
use serde_json::Value;
use std::path::Path;

/// Asks the vision model one question about a picture: (the question, the picture as base64) to its answer.
pub type Look<'a> = &'a dyn Fn(&str, &str) -> Result<String, String>;

/// eyes.js eyesModel.
pub fn model(cfg: &Value) -> String {
    js::trim(&js::string_or_empty(js::at(cfg, &["models", "eyes"]))).to_string()
}

/// eyes.js eyesOn: a vision model is picked and "Visual check" is on.
pub fn on(cfg: &Value) -> bool {
    !model(cfg).is_empty() && crate::hands::settings(cfg)["eyesCheck"] != false
}

/// eyes.js eyesPrompt. expect = what should be true afterwards; ask = a free question.
pub fn prompt(expect: &str, ask: &str) -> String {
    if !ask.is_empty() {
        return format!("This is a picture of a window on a computer screen. Answer this question about it in plain words, in at most three sentences, saying only what you can see: {}", js::slice(ask, 400));
    }
    format!("This is a picture of a window on a computer screen, taken right after an action. Is this true of what you see: \"{}\"? Answer on the first line with exactly one word: yes, no or unsure. Then one short sentence saying what the picture shows that made you answer that.", js::slice(expect, 300))
}

/// eyes.js eyesVerdict: yes / no / unsure from the first word of the answer (None when the model didn't follow the form).
pub fn verdict(text: &str) -> Option<&'static str> {
    let t = js::trim(text).to_lowercase();
    let t = t.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '_');
    for (w, v) in [("not sure", "unsure"), ("unsure", "unsure"), ("yes", "yes"), ("no", "no")] {
        if let Some(rest) = t.strip_prefix(w) {
            if rest.chars().next().is_none_or(|c| !(c.is_alphanumeric() || c == '_')) {
                return Some(v);
            }
        }
    }
    None
}

/// The answer without its first word (eyes.js `saw`).
fn saw(reply: &str) -> String {
    let lower = reply.to_lowercase();
    let start = lower.len() - lower.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '_').len();
    let rest = &lower[start..];
    let word = ["not sure", "unsure", "yes", "no"].into_iter().find(|w| rest.starts_with(w)).map_or(0, str::len);
    let after = &reply[start + word..];
    js::trim(after.trim_start_matches(|c: char| c.is_whitespace() || ".:,-".contains(c))).to_string()
}

/// eyes.js eyesCheck: the tool result's line. `why` is the Hand's reason a look can't happen ('' when it can); `file`
/// the picture of the window or page.
pub fn check(cfg: &Value, why: &str, look: Option<Look>, file: Option<&Path>, expect: &str, ask: &str) -> String {
    if !why.is_empty() {
        return format!("(Not checked by eye: {why}.)");
    }
    let Some(look) = look else { return "(Not checked by eye: no vision model can be asked from here.)".into() };
    let Some(pic) = file.filter(|f| f.is_file()).and_then(|f| std::fs::read(f).ok()) else {
        return "(Not checked by eye: no picture of the window was taken.)".into();
    };
    let b64 = crate::refs::base64(&pic);
    let reply = match look(&prompt(expect, ask), &b64) {
        Ok(r) => js::trim(&r).to_string(),
        Err(e) => {
            crate::logbook::log(cfg, "hands", &format!("eyes check failed: {e}"));
            return format!("(Not checked by eye: the vision model didn't answer: {e}.)");
        }
    };
    if reply.is_empty() {
        return "(Not checked by eye: the vision model gave no answer.)".into();
    }
    if !ask.is_empty() {
        crate::logbook::log(cfg, "hands", &format!("eyes: asked \"{}\": {}", js::slice(ask, 80), js::slice(&reply, 120)));
        return format!("Vision model (what it sees in the picture): {}", js::slice(&reply, 600));
    }
    let v = verdict(&reply);
    let saw = saw(&reply);
    crate::logbook::log(cfg, "hands", &format!("eyes check \"{}\": {} ({})", js::slice(expect, 80), v.unwrap_or("unclear"), js::slice(&saw, 120)));
    match v {
        Some("yes") => js::trim(&format!("Visual check: yes, it looks right. {saw}")).to_string(),
        Some("no") => js::trim(&format!("Visual check: no, the screen doesn't show \"{}\". {saw} Look at the window again before doing anything else; don't repeat the same step blindly.", js::slice(expect, 120))).to_string(),
        _ => js::trim(&format!("Visual check: unsure. {} Look at the window to be certain.", if saw.is_empty() { js::slice(&reply, 300) } else { saw })).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_verdict_is_the_first_word() {
        assert_eq!(verdict("Yes. The dialog is closed."), Some("yes"));
        assert_eq!(verdict("  no: still open"), Some("no"));
        assert_eq!(verdict("Not sure, it is blurry"), Some("unsure"));
        assert_eq!(verdict("Nobody knows"), None);
        assert_eq!(saw("Yes. The dialog is closed."), "The dialog is closed.");
        assert_eq!(saw("Not sure, it is blurry"), "it is blurry");
    }

    #[test]
    fn a_look_asks_the_vision_model_with_the_picture() {
        let dir = std::env::temp_dir().join(format!("ls-eyes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("p.png");
        std::fs::write(&file, b"png").unwrap();
        let cfg = json!({ "models": { "eyes": "vision.gguf" } });
        assert!(on(&cfg));
        let asked = std::cell::RefCell::new(Vec::new());
        let look = |q: &str, b: &str| {
            asked.borrow_mut().push((q.to_string(), b.to_string()));
            Ok::<_, String>("No. The Save dialog is still open.".to_string())
        };
        let line = check(&cfg, "", Some(&look), Some(&file), "the file is saved", "");
        assert_eq!(line, "Visual check: no, the screen doesn't show \"the file is saved\". The Save dialog is still open. Look at the window again before doing anything else; don't repeat the same step blindly.");
        assert!(asked.borrow()[0].0.contains("Is this true of what you see: \"the file is saved\"?"));
        assert_eq!(asked.borrow()[0].1, "cG5n");
        let line = check(&cfg, "", Some(&|_: &str, _: &str| Ok("A text editor with one line.".into())), Some(&file), "", "what is open?");
        assert_eq!(line, "Vision model (what it sees in the picture): A text editor with one line.");
        assert_eq!(check(&cfg, "", Some(&|_: &str, _: &str| Err("engine lost".into())), Some(&file), "x", ""), "(Not checked by eye: the vision model didn't answer: engine lost.)");
        assert_eq!(check(&cfg, "", Some(&look), Some(&dir.join("none.png")), "x", ""), "(Not checked by eye: no picture of the window was taken.)");
        assert_eq!(check(&cfg, "\"Visual check\" is off", Some(&look), Some(&file), "x", ""), "(Not checked by eye: \"Visual check\" is off.)");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
