// Read and search documents (my-docs.js; Settings, How Bob works; off unless switched on): find_in_documents, a plain
// word search through the folders Bob may read, inside Word, Excel, PowerPoint, OpenDocument, e-book, Rich Text and
// PDF files (doc_text.rs) as well as text files and in file names.
//
// Refused by name: Semantic document search (doc-index.js, an index the housekeeper makes), "Cite page and line"
// (doc-more.js docPlaces), notes folders (Search notes apps), more than one find (the order the system lists each
// folder in decides the order of the finds), a search cut short (its first finds depend on that order too), and a
// document whose words pass the 400,000 characters Node keeps of a document read before.

use super::doc_text::{self, DOC_EXT};
use super::{jsre, run_tools, unsupported, Built, Env};
use crate::js;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const TEXT_EXT: &[&str] = &["txt", "md", "markdown", "csv", "tsv", "json", "log", "html", "htm", "xml", "yml", "yaml", "ini", "toml", "tex", "srt", "vtt"];
const SKIP_DIRS: &[&str] = &["node_modules", ".git", ".svn", ".hg", "__pycache__", "$recycle.bin", "system volume information", "appdata", ".cache", "library", ".trash", "binaries", "intermediate", "deriveddatacache"];
const MAX_FILES: usize = 5000;
const MAX_HITS: usize = 30;
const TEXT_BYTES: u64 = 5 * 1024 * 1024;
const DOC_BYTES: u64 = 25 * 1024 * 1024;
const DEPTH: usize = 12;
/// wordsOf keeps this much of a document's words for the next time it is read.
const CACHE_CHARS: usize = 400_000;

/// my-docs.js docToolsOn.
pub fn on(cfg: &Value) -> bool {
    cfg.get("docTools") == Some(&Value::Bool(true))
}

/// terms: the words to look for, lower case, quotes taken off, two letters or more, at most 8.
fn terms(q: &str) -> Vec<String> {
    let low = q.to_lowercase();
    // split(/\s+/): the empty pieces at the ends go with the two-letter rule.
    low.split(js::is_js_space)
        .map(|w| jsre::replace(r#"^["']|["']$"#, "g", w, ""))
        .filter(|w| js::len16(w) > 1)
        .take(8)
        .collect()
}

fn ext_of(name: &str) -> String {
    doc_text::ext_of(name)
}

/// readWords: the words of a file within the size limits ('' when too big or unreadable).
fn read_words(file: &Path, size: u64) -> Built<String> {
    let name = js::ps(file);
    if DOC_EXT.contains(&ext_of(&name).as_str()) {
        if size > DOC_BYTES.min(doc_text::MAX_DOC_BYTES) {
            return Ok(String::new());
        }
        let text = doc_text::doc_text(file).unwrap_or_default();
        if js::len16(&text) > CACHE_CHARS {
            return unsupported("a document whose words pass 400,000 characters (my-docs.js keeps only that much of it for the next search)");
        }
        return Ok(text);
    }
    if size > TEXT_BYTES {
        return Ok(String::new());
    }
    Ok(std::fs::read(file).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default())
}

/// snippet: the text around the first word found, 200 characters, spaces squashed.
fn snippet(text: &str, ts: &[String]) -> String {
    let s: Vec<u16> = jsre::replace(r"\s+", "g", text, " ").encode_utf16().collect();
    let low = String::from_utf16_lossy(&s).to_lowercase();
    let low16: Vec<u16> = low.encode_utf16().collect();
    let w: Vec<u16> = ts[0].encode_utf16().collect();
    let at = if w.is_empty() { Some(0) } else { low16.windows(w.len()).position(|x| x == w.as_slice()) };
    let i = at.map_or(0, |a| a.saturating_sub(60));
    let end = (i + 200).min(s.len());
    let body = if i < s.len() { String::from_utf16_lossy(&s[i..end]) } else { String::new() };
    format!("{}{body}{}", if i > 0 { "\u{2026}" } else { "" }, if s.len() > i + 200 { "\u{2026}" } else { "" })
}

struct Hit {
    file: String,
    inside: bool,
    snippet: String,
}

struct Walk<'a> {
    env: &'a Env,
    want: Vec<&'static str>,
    ts: Vec<String>,
    scanned: usize,
    stopped: &'static str,
    hits: Vec<Hit>,
}

impl Walk<'_> {
    fn walk(&mut self, dir: &Path, depth: usize) -> Built<()> {
        if !self.stopped.is_empty() || depth > DEPTH {
            return Ok(());
        }
        let Ok(list) = std::fs::read_dir(dir) else { return Ok(()) };
        for e in list.flatten() {
            if !self.stopped.is_empty() {
                return Ok(());
            }
            if self.scanned >= MAX_FILES {
                self.stopped = "files";
                return Ok(());
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let full = dir.join(&name);
            if name.starts_with('.') || name.starts_with("~$") || run_tools::is_sensitive(self.env, &full)? {
                continue;
            }
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                if !SKIP_DIRS.contains(&name.to_lowercase().as_str()) {
                    self.walk(&full, depth + 1)?;
                }
                continue;
            }
            if !kind.is_file() || !self.want.contains(&ext_of(&name).as_str()) {
                continue;
            }
            self.scanned += 1;
            let Ok(meta) = std::fs::metadata(&full) else { continue };
            if self.hits.len() >= MAX_HITS {
                self.stopped = "hits";
                return Ok(());
            }
            let base = jsre::replace(r"[-_.]", "g", &name.to_lowercase(), " ");
            let text = read_words(&full, meta.len())?;
            let low = text.to_lowercase();
            if !self.ts.iter().all(|w| low.contains(w.as_str()) || base.contains(w.as_str())) {
                continue;
            }
            let inside = self.ts.iter().any(|w| low.contains(w.as_str()));
            let found: Vec<String> = self.ts.iter().filter(|w| low.contains(w.as_str())).cloned().collect();
            self.hits.push(Hit { file: js::ps(&full), inside, snippet: if inside { snippet(&text, &found) } else { String::new() } });
        }
        Ok(())
    }
}

/// `${x}` for a value as a JavaScript template writes it.
fn tpl(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(v) => js::string(Some(v)),
    }
}

/// find_in_documents's run (findDocsTool). Err is the plain reason Node throws.
pub fn find(env: &Env, args: &Value) -> Built<Result<String, String>> {
    let cfg = &env.cfg;
    if !on(cfg) {
        return Ok(Ok("Searching inside documents is off. It's in Settings, How Bob works: \"Read and search documents\".".into()));
    }
    let read_roots: Vec<String> = cfg.get("readRoots").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    let inn = cfg.get("innDir").and_then(Value::as_str).unwrap_or("");
    let mut roots: Vec<PathBuf> = read_roots.iter().filter(|r| r.as_str() != inn).map(PathBuf::from).collect();
    let folder = args.get("folder").filter(|v| js::truthy(Some(v)));
    if let Some(f) = folder {
        let f = js::string(Some(f));
        if !js::is_abs(&f) {
            return Ok(Err("Give the folder as a full path.".into()));
        }
        let f = js::resolve(Path::new(&f));
        if !read_roots.iter().any(|r| run_tools::is_inside(Path::new(r), &f)) {
            return Ok(Err(format!("I'm not allowed to look in {}. I may read: {}", js::ps(&f), read_roots.join("; "))));
        }
        if run_tools::is_sensitive(env, &f)? {
            return Ok(Err("That folder holds keys or passwords, so it stays off-limits.".into()));
        }
        roots = vec![f];
    }
    if roots.is_empty() {
        return Ok(Ok("There are no folders of yours I may read on this replicant matrix (no Documents, Desktop or Downloads folder).".into()));
    }
    let words = args.get("words");
    let ts = terms(&if js::truthy(words) { js::string(words) } else { String::new() });
    if ts.is_empty() {
        return Ok(Err("Give me a word or two to look for (at least 2 letters).".into()));
    }
    let kind = args.get("kind").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "any".into());
    let want: Vec<&'static str> = match kind.as_str() {
        "documents" => DOC_EXT.to_vec(),
        "text" => TEXT_EXT.to_vec(),
        _ => DOC_EXT.iter().chain(TEXT_EXT.iter()).copied().collect(),
    };
    let mut w = Walk { env, want, ts, scanned: 0, stopped: "", hits: Vec::new() };
    for r in &roots {
        if !w.stopped.is_empty() {
            break;
        }
        w.walk(r, 0)?;
    }
    if w.hits.len() > 1 {
        return unsupported("find_in_documents with more than one find (Node lists them in the order the system lists each folder)");
    }
    if !w.stopped.is_empty() {
        return unsupported("find_in_documents cut short (its first finds depend on the order the system lists each folder)");
    }
    let tail = format!("{} {} looked at.", w.scanned, if w.scanned == 1 { "file" } else { "files" });
    Ok(Ok(if w.hits.is_empty() {
        format!("Nothing has all of \"{}\". {tail}", tpl(words))
    } else {
        let rows: Vec<String> = w.hits.iter().map(|h| if h.inside { format!("{}\n  {}", h.file, h.snippet) } else { format!("{} (in the name)", h.file) }).collect();
        format!("{}\n\n{tail}", rows.join("\n"))
    }))
}

/// The one-line summary.
pub fn summary(args: &Value) -> String {
    let folder = args.get("folder").filter(|v| js::truthy(Some(v)));
    format!("search my documents for \"{}\"{}", tpl(args.get("words")), folder.map(|f| format!(" in {}", js::string(Some(f)))).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_as_node() {
        assert_eq!(terms("  \"Budget\" 2026 a 'plan' "), vec!["budget", "2026", "plan"]);
        assert!(terms("a b").is_empty());
    }

    #[test]
    fn snippet_as_node() {
        let t = format!("{} needle here", "x ".repeat(50));
        let s = snippet(&t, &["needle".to_string()]);
        assert!(s.starts_with('\u{2026}'));
        assert!(s.contains("needle here"));
        assert_eq!(snippet("short needle", &["needle".to_string()]), "short needle");
    }
}
