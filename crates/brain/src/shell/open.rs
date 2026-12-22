// Opening things on this computer and the side panel's document view: POST /api/open (a file with its own app, or
// shown in its folder), POST /api/open-at (a file:line link in your editor), POST /api/clipboard, GET /api/file/doc
// (a document's words, tables and slides) and GET /api/file/pdf (a PDF as its pages).
//
// files.js openFile, job-open.js openAt and server.js's routes. Lightsmith's window opens, shows and copies when it is
// attached (shell/window.rs); without it, Windows' Explorer opens and shows as it does for Node, and elsewhere the
// system's opener (open on a Mac, xdg-open on Linux) does, where Node refused.

use crate::files::{allowed_file, describe, in_inn, resolve_mention, serve_file};
use crate::js;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::path::Path;

/// files.js OPEN_OK: what opens with its own app. Programs, scripts, shortcuts and web pages stay shut.
fn can_open(file: &Path, dir: bool) -> bool {
    let ext = file.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    dir || crate::files::OPEN_OK.contains(&ext.as_str())
}

/// A file a route may open: inside the folders Lightsmith may open and still there.
fn openable(b: &Brain, cfg: &Value, p: &str) -> Result<std::path::PathBuf, String> {
    let file = resolve_mention(cfg, &b.machine, &json!(p)).ok().flatten();
    let Some(file) = file.filter(|f| allowed_file(b, cfg, f)) else { return Err("That file is outside the folders Lightsmith may open.".into()) };
    if !file.exists() {
        return Err("That file isn't there any more.".into());
    }
    Ok(file)
}

/// The system's own way to open a file or show it in its folder, without Lightsmith's window.
pub(super) fn system_open(b: &Brain, file: &Path, reveal: bool) -> bool {
    let f = js::ps(file);
    match b.machine.platform.as_str() {
        "win32" => {
            let root = b.machine.env.get("SystemRoot").filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| "C:\\Windows".into());
            b.outside.launch(&format!("{root}\\explorer.exe"), &[if reveal { format!("/select,{f}") } else { f }])
        }
        "darwin" => b.outside.launch("/usr/bin/open", &if reveal { vec!["-R".to_string(), f] } else { vec![f] }),
        _ => {
            let target = if reveal { file.parent().map(js::ps).unwrap_or(f) } else { f };
            b.outside.launch("xdg-open", &[target])
        }
    }
}

/// Shows a file this app just wrote in its folder: in the window's own way, else the system's.
pub fn reveal(b: &Brain, file: &str) -> bool {
    let p = Path::new(file);
    b.outside.window(&json!({ "do": "reveal", "path": file })) || system_open(b, p, true)
}

/// files.js openFile: open with the file's own app, or show it in its folder.
pub fn open_file(b: &Brain, cfg: &Value, p: &str, reveal: bool) -> Result<std::path::PathBuf, String> {
    let file = openable(b, cfg, p)?;
    if !reveal && !can_open(&file, file.is_dir()) {
        return Err("Lightsmith doesn't open that kind of file (programs, scripts, shortcuts and web pages stay shut). Use Show in folder instead.".into());
    }
    let f = js::ps(&file);
    let told = b.outside.window(&json!({ "do": if reveal { "reveal" } else { "open" }, "path": f }));
    if !told && !system_open(b, &file, reveal) {
        return Err("This computer has no program to open it with.".into());
    }
    Ok(file)
}

fn body_str(c: &Call, k: &str) -> String {
    js::string_or_empty(c.body.as_ref().and_then(|v| v.get(k)))
}

/// POST /api/open { path, reveal }: only on this computer.
pub fn post_open(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, super::LOCAL_ONLY);
    }
    let reveal = c.body.as_ref().and_then(|v| v.get("reveal")) == Some(&Value::Bool(true));
    let cfg = b.cfg();
    match open_file(b, &cfg, &body_str(c, "path"), reveal) {
        Ok(file) => {
            crate::logbook::log(&cfg, "open", &format!("{} {}", if reveal { "showed in folder" } else { "opened" }, super::base(&file)));
            Reply::ok(json!({ "ok": true }))
        }
        Err(e) => Reply::err(409, &e),
    }
}

/// POST /api/clipboard { text }: only on this computer, and only with Lightsmith's window (Node's bobShell.copy).
pub fn post_clipboard(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, super::LOCAL_ONLY);
    }
    let text = c.body.as_ref().and_then(|v| v.get("text")).filter(|t| !t.is_null()).map(|t| js::string(Some(t))).unwrap_or_default();
    let text: String = js::slice(&text, 2_000_000);
    Reply::ok(json!({ "ok": b.outside.window(&json!({ "do": "copy", "text": text })) }))
}

/// encodeURI: everything but letters, digits and ;,/?:@&=+$-_.!~*'()# written as %XX of its UTF-8 bytes.
fn encode_uri(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() || ";,/?:@&=+$-_.!~*'()#".contains(ch) {
            out.push(ch);
        } else {
            let mut buf = [0u8; 4];
            for byte in ch.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

/// job-helps.js editorUrl: vscode://file/<path>:<line> (or cursor, vscodium); '' for the system's choice.
pub fn editor_url(editor: &str, file: &str, line: f64) -> String {
    if !["vscode", "cursor", "vscodium"].contains(&editor) {
        return String::new();
    }
    let f = file.replace('\\', "/");
    let at = if line > 0.0 { format!(":{}", line.floor() as i64) } else { String::new() };
    format!("{editor}://file/{}{at}", encode_uri(f.trim_start_matches('/')).replace('#', "%23").replace('?', "%3F"))
}

/// job-open.js openAt: a file at a line in your editor; scripts are only shown in their folder when the editor is the
/// system's choice. Ok((file, how)).
pub fn open_at(b: &Brain, cfg: &Value, p: &str, line: f64) -> Result<(std::path::PathBuf, String), String> {
    let file = openable(b, cfg, p)?;
    let helps = crate::config::clean_job_helps(cfg.get("jobHelps"));
    let editor = helps["editor"].as_str().unwrap_or("vscode").to_string();
    let url = editor_url(&editor, &js::ps(&file), line);
    if url.is_empty() {
        let file = open_file(b, cfg, &js::ps(&file), true)?;
        return Ok((file, "folder".into()));
    }
    if !b.outside.window(&json!({ "do": "url", "url": url })) {
        let (cmd, args) = match b.machine.platform.as_str() {
            "win32" => ("rundll32", vec!["url.dll,FileProtocolHandler".to_string(), url]),
            "darwin" => ("open", vec![url]),
            _ => ("xdg-open", vec![url]),
        };
        b.outside.launch(cmd, &args);
    }
    Ok((file, editor))
}

/// POST /api/open-at { path, line }: only on this computer.
pub fn post_open_at(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, super::LOCAL_ONLY);
    }
    let cfg = b.cfg();
    let line = js::number(c.body.as_ref().and_then(|v| v.get("line")));
    let line = if line.is_nan() { 0.0 } else { line };
    match open_at(b, &cfg, &body_str(c, "path"), line) {
        Ok((file, how)) => {
            let at = if line != 0.0 { format!(" at line {}", js::num(line)) } else { String::new() };
            crate::logbook::log(&cfg, "open", &format!("opened {}{at} ({how})", js::ps(&file)));
            Reply::ok(json!({ "ok": true, "how": how }))
        }
        Err(e) => Reply::err(409, &e),
    }
}

/// files.js docViewOn: "Documents in the side panel".
fn doc_view_on(cfg: &Value) -> bool {
    cfg.get("docView") == Some(&Value::Bool(true))
}

fn viewable_doc(name: &str) -> bool {
    let ext = crate::agent::doc_text::ext_of(name);
    crate::agent::doc_text::DOC_EXT.contains(&ext.as_str()) || crate::agent::doc_text::OLD_EXT.contains(&ext.as_str())
}

/// files.js docPeek: a document's words for the side panel, or { off } while the switch is off.
pub fn doc_peek(b: &Brain, cfg: &Value, p: &str) -> Value {
    let Ok(d) = describe(b, cfg, &json!(p)) else { return json!({ "ok": false }) };
    let name = d["name"].as_str().unwrap_or("").to_string();
    if d["ok"] != true || d["kind"] == "folder" || !viewable_doc(&name) {
        return json!({ "ok": false });
    }
    let path = d["path"].as_str().unwrap_or("").to_string();
    let ext = format!(".{}", crate::agent::doc_text::ext_of(&path));
    if !doc_view_on(cfg) {
        return json!({ "ok": true, "off": true, "name": name, "ext": ext });
    }
    match crate::agent::doc_text::doc_text(Path::new(&path)) {
        Ok(text) => {
            let cut = js::len16(&text) >= crate::agent::doc_text::MAX_OUT;
            json!({ "ok": true, "name": name, "ext": ext, "text": text, "cut": cut, "bytes": d["bytes"] })
        }
        Err(e) if e.plain => json!({ "ok": true, "name": name, "ext": ext, "error": e.message }),
        Err(_) => json!({ "ok": true, "name": name, "ext": ext, "error": "I couldn't read that file. It may be damaged, locked by a password, or still being saved." }),
    }
}

/// GET /api/file/doc?path=: over the home network only what is in the inn.
pub fn get_file_doc(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let p = c.q("path").unwrap_or("").to_string();
    let d = describe(b, &cfg, &json!(p)).unwrap_or(json!({ "ok": false }));
    if d["ok"] != true || (!c.local && !in_inn(&cfg, d["path"].as_str().unwrap_or(""))) {
        return Reply::err(404, "not found");
    }
    let r = doc_peek(b, &cfg, &p);
    if r["ok"] == true {
        Reply::ok(r)
    } else {
        Reply::err(404, "not found")
    }
}

/// files.js pdfFile: a real PDF (it starts with %PDF-) while the switch is on.
fn pdf_file(b: &Brain, cfg: &Value, p: &str) -> Option<String> {
    if !doc_view_on(cfg) {
        return None;
    }
    let d = describe(b, cfg, &json!(p)).ok()?;
    let path = d["path"].as_str().unwrap_or("").to_string();
    if d["ok"] != true || d["kind"] == "folder" || crate::agent::doc_text::ext_of(&path) != "pdf" {
        return None;
    }
    let mut head = [0u8; 5];
    let mut f = std::fs::File::open(&path).ok()?;
    std::io::Read::read_exact(&mut f, &mut head).ok()?;
    (&head == b"%PDF-").then_some(path)
}

/// GET /api/file/pdf?path=: always sent as a PDF (never sniffed as a page), never framed by another site.
pub fn get_file_pdf(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let Some(path) = pdf_file(b, &cfg, c.q("path").unwrap_or("")) else { return Reply::err(404, "not found") };
    if !c.local && !in_inn(&cfg, &path) {
        return Reply::err(404, "not found");
    }
    let p = Path::new(&path);
    let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
    serve_file(&dir, &super::base(p), &[("x-content-type-options", "nosniff"), ("x-frame-options", "SAMEORIGIN"), ("content-disposition", "inline")])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_links_are_written_as_bob_writes_them() {
        assert_eq!(editor_url("vscode", "C:\\work\\a b#1.rs", 12.7), "vscode://file/C:/work/a%20b%231.rs:12");
        assert_eq!(editor_url("cursor", "/home/x/é?.md", 0.0), "cursor://file/home/x/%C3%A9%3F.md");
        assert_eq!(editor_url("system", "/a", 3.0), "");
        assert_eq!(editor_url("notepad", "/a", 3.0), "");
    }
}
