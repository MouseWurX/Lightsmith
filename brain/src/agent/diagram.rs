//! make_diagram (Bob's diagram.js): flowcharts, mind maps, timelines and more, written by the model as Mermaid text.
//! The text is tidied, checked, and kept as a .mmd file in the pictures folder, and a `diagram` event tells the chat.
//! A picture of it (PNG, SVG or PDF) is made by a window that draws Mermaid, which sends the finished file to
//! POST /api/diagram/save (shell/save.rs); `save_to` waits here until then. Lightsmith's own window doesn't draw
//! Mermaid yet, so the answers say so rather than promise a drawing.

use super::jsre;
use super::{Built, Env};
use crate::js;
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

/// The diagram types Mermaid draws. The first word of the text must be one of them.
const KINDS: &[&str] = &["flowchart", "graph", "sequenceDiagram", "classDiagram", "stateDiagram", "stateDiagram-v2", "erDiagram", "journey", "gantt", "pie", "mindmap", "timeline", "quadrantChart", "gitGraph", "sankey-beta", "xychart-beta", "block-beta", "kanban", "requirementDiagram", "C4Context", "packet-beta", "architecture-beta", "radar-beta", "treemap-beta"];
pub const FORMATS: &[&str] = &["png", "svg", "pdf"];

fn first_word(line: &str) -> &str {
    line.trim().split(|c: char| c.is_whitespace() || c == ';').next().unwrap_or("")
}

/// The Mermaid text, tidied: code fences off, Windows line ends, a missing "flowchart TD" put back when the lines are
/// plainly arrows, and flowchart labels with brackets or punctuation quoted (small models often forget, and Mermaid
/// then refuses the whole diagram). Err is a plain message the model can act on.
pub fn clean_mermaid(text: &str) -> Result<String, String> {
    let s = text.replace("\r\n", "\n").replace('\r', "\n");
    let s = jsre::replace(r"^```\s*(?:mermaid)?\s*\n?", "i", js::trim(&s), "");
    let s = jsre::replace(r"\n?```\s*$", "", &s, "");
    let mut s = jsre::replace(r"^mermaid\s*\n", "i", js::trim(&s), "");
    if s.is_empty() {
        return Err("The diagram was empty. Write it in Mermaid, starting with a type such as \"flowchart TD\".".into());
    }
    if js::len16(&s) > 20_000 {
        return Err("That diagram is too long (over 20,000 characters). Split it into smaller diagrams.".into());
    }
    let lines: Vec<&str> = s.split('\n').collect();
    let real = |l: &&&str| !l.trim().is_empty() && !l.trim_start().starts_with("%%") && l.trim() != "---";
    // A front-matter block (title, config) may come first.
    let from = if lines[0].trim() == "---" { lines.iter().skip(1).position(|l| *l == "---").map_or(0, |i| i + 2) } else { 0 };
    let mut kind = lines[from..].iter().find(real).map_or("", |l| first_word(l)).to_string();
    if !KINDS.contains(&kind.as_str()) {
        if !lines.iter().any(|l| ["-->", "---", "==>", "-.->"].iter().any(|a| l.contains(a))) {
            return Err(format!("A diagram has to start with its type, such as \"flowchart TD\", \"sequenceDiagram\", \"mindmap\" or \"timeline\" (it started with \"{}\").", js::slice(&kind, 40)));
        }
        s = format!("flowchart TD\n{s}");
        kind = "flowchart".into();
    }
    if kind == "flowchart" || kind == "graph" {
        // A[Start (here)] becomes A["Start (here)"]; the same for {decisions}, and for |labels on arrows|.
        let quoted = |t: &str| t.trim().len() > 1 && t.trim().starts_with('"') && t.trim().ends_with('"');
        let odd = |t: &str| t.contains(|c| "()[]{}<>|;:#&\"".contains(c));
        let fix = |l: &str| -> String {
            let shape = |l: &str, re: &str, open: &str, close: &str| {
                jsre::js(re, "g").replace_all(l, |c: &fancy_regex::Captures| if quoted(&c[2]) || !odd(&c[2]) { c[0].to_string() } else { format!("{}{open}\"{}\"{close}", &c[1], c[2].replace('"', "'")) }).into_owned()
            };
            let l = shape(l, r"(\b[\w-]+)\[(?!\[|\/|\\|\()([^\]\n]*?)\](?!\])", "[", "]");
            let l = shape(&l, r"(\b[\w-]+)\{(?!\{)([^}\n]*?)\}(?!\})", "{", "}");
            jsre::js(r"\|([^|\n]*[()[\]{}<>;#&][^|\n]*)\|", "g").replace_all(&l, |c: &fancy_regex::Captures| if quoted(&c[1]) { c[0].to_string() } else { format!("|\"{}\"|", c[1].replace('"', "'")) }).into_owned()
        };
        s = s.split('\n').map(fix).collect::<Vec<_>>().join("\n");
    }
    Ok(s)
}

/// A diagram's name, and where a copy goes once a window has drawn it as `format` (make_diagram's save_to). Kept only
/// until that file is saved, the newest 20.
struct Wait {
    name: String,
    format: String,
    save_to: String,
}
static WAITS: Mutex<Vec<Wait>> = Mutex::new(Vec::new());

fn waits() -> std::sync::MutexGuard<'static, Vec<Wait>> {
    WAITS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The save_to waiting for this diagram in this format, taken off the list (saveExport's copy).
pub fn take_wait(name: &str, format: &str) -> Option<String> {
    let mut w = waits();
    let i = w.iter().position(|x| x.name == name && x.format == format)?;
    Some(w.remove(i).save_to)
}

/// The tool. `ask` is the person's message: a type named there ("as a png") is the format when the call gives none.
pub fn run(env: &Env, args: &Value, now: i64, ask: &str, emit: Option<&dyn Fn(Value)>) -> Built<Result<String, String>> {
    let source = match clean_mermaid(&js::string_or_empty(args.get("mermaid"))) {
        Ok(s) => s,
        Err(e) => return Ok(Err(e)),
    };
    let t = js::slice(js::trim(&js::string_or_empty(args.get("title"))), 80);
    let t = if t.is_empty() { "Diagram".to_string() } else { t };
    let mut format = js::string_or_empty(args.get("format")).to_lowercase();
    // save_to: its ending picks the type (png when it has none); checked now, so a refused folder says so at once.
    let save_to = js::string_or_empty(args.get("save_to"));
    if !save_to.is_empty() {
        let e = super::doc_text::ext_of(&save_to);
        let e = e.trim_start_matches('.');
        if !e.is_empty() && !FORMATS.contains(&e) {
            return Ok(Ok(format!("Error: diagrams save as .png, .svg or .pdf, not .{e}. Nothing was drawn. Call make_diagram again with one of those.")));
        }
        if !e.is_empty() {
            format = e.to_string();
        } else if format.is_empty() {
            format = "png".into();
        }
        if let Some(dest) = super::making::where_to(&env.cfg, &save_to, &format!("{t}.{format}"), &env.home_dir) {
            let stop = AtomicBool::new(false);
            let ox = super::office_hand::Ox::new(env, now, std::sync::Arc::new(super::office_hand::Real), &stop)?;
            if let Err(e) = super::office_hand::can_write(&ox, &dest) {
                return Ok(Ok(format!("Error: not saved to {save_to} ({e}). Nothing was drawn yet.")));
            }
        }
    }
    let today = js::slice(&js::iso_time(now as f64), 10);
    let (file, name) = match super::data::save_diagram(env, &t, &source, &today) {
        Ok(x) => x,
        Err(e) => return Ok(Err(e)),
    };
    let file = js::ps(&file);
    if !FORMATS.contains(&format.as_str()) {
        format = Some(super::making::named_type(ask)).filter(|n| FORMATS.contains(&n.as_str())).unwrap_or_default();
    }
    if let Some(emit) = emit {
        let mut ev = json!({ "type": "diagram", "url": format!("/images/{}", crate::files::encode_uri_component(&name)), "file": file, "title": t });
        if !format.is_empty() {
            ev["format"] = json!(format);
        }
        emit(ev);
    }
    let picture = if !save_to.is_empty() {
        let mut w = waits();
        w.push(Wait { name, format: format.clone(), save_to: save_to.clone() });
        let extra = w.len().saturating_sub(20);
        w.drain(..extra);
        format!("The chat window doesn't draw diagrams as pictures yet, so no {} file was saved to {save_to}: say so.", format.to_uppercase())
    } else if !format.is_empty() {
        format!("The chat window doesn't draw diagrams as pictures yet, so there is no {} file: say so.", format.to_uppercase())
    } else {
        "The chat shows the file; it doesn't draw the picture yet, so say where the diagram is.".into()
    };
    Ok(Ok(format!("Made the diagram \"{t}\". Its Mermaid text is kept in {file}. {picture} To change it, call make_diagram again with the whole diagram. Tell the user in one short line; don't paste the Mermaid text unless asked.")))
}

pub fn summary(args: &Value) -> String {
    format!("diagram: {}", js::slice(&if js::truthy(args.get("title")) { js::string(args.get("title")) } else { "diagram".into() }, 60))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mermaid_is_tidied() {
        let ok = |s: &str| clean_mermaid(s).unwrap();
        assert_eq!(ok("```mermaid\nflowchart TD\r\nA[Start (here)] --> B{Is it ok?}\n```"), "flowchart TD\nA[\"Start (here)\"] --> B{Is it ok?}");
        assert_eq!(ok("A --> B"), "flowchart TD\nA --> B");
        assert_eq!(ok("graph LR\nA[\"x (y)\"] -->|a & b| B[(db)]\nC[[sub]]"), "graph LR\nA[\"x (y)\"] -->|\"a & b\"| B[(db)]\nC[[sub]]");
        assert_eq!(ok("%% note\nmindmap\n  root((a))"), "%% note\nmindmap\n  root((a))");
        assert_eq!(ok("---\ntitle: T\n---\npie\n\"a\": 1"), "---\ntitle: T\n---\npie\n\"a\": 1");
        assert!(clean_mermaid("``` \n```").unwrap_err().contains("empty"));
        assert!(clean_mermaid("Here is a chart").unwrap_err().contains("it started with \"Here\""));
    }

    #[test]
    fn a_wait_is_taken_once_and_only_in_its_format() {
        waits().push(Wait { name: "w-test.mmd".into(), format: "png".into(), save_to: "~/a.png".into() });
        assert_eq!(take_wait("w-test.mmd", "svg"), None);
        assert_eq!(take_wait("w-test.mmd", "png").as_deref(), Some("~/a.png"));
        assert_eq!(take_wait("w-test.mmd", "png"), None);
    }
}
