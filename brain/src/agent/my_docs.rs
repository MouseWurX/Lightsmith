// my-docs.js and doc-more.js: "Read and search documents" (docTools). read_file reads documents as text
// (run_tools.rs, through doc_text.rs); this is find_in_documents: a word search through the folders the assistant may
// read, inside documents and text files and in file names, done when asked and capped in files (5,000), finds (30),
// depth (12) and time (25 seconds). Hidden files, Office's lock files, secret files and program folders are skipped.
// The words of documents read lately are kept in memory only (300 files), never on the drive.
//
// Also ported: "Cite page and line" (docPlaces: the page, slide, sheet, paragraph or line of each of the first ten
// finds) and "Search notes apps" (notesFolders: an Obsidian vault's notes read without their settings block, [[link]]
// brackets and #tag marks; the folders themselves join readRoots in config.rs).
//
// With Semantic document search (docMeaning) on, files that mean the same in other words follow the word finds, from
// the document index (doc_index.rs).
//
// Where Lightsmith differs: folders are walked sorted by name (Node takes the order the system lists them in, which no
// two computers need agree on).

use super::doc_text::{self, DOC_EXT};
use super::jsre;
use super::run_tools::{is_inside, is_sensitive, is_sensitive_in};
use super::{Built, Env};
use crate::js;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

pub const TEXT_EXT: &[&str] = &["txt", "md", "markdown", "csv", "tsv", "json", "log", "html", "htm", "xml", "yml", "yaml", "ini", "toml", "tex", "srt", "vtt"];
const MAX_FILES: usize = 5000;
const MAX_HITS: usize = 30;
const MAX_TIME: std::time::Duration = std::time::Duration::from_secs(25);
const TEXT_BYTES: u64 = 5 * 1024 * 1024;
const DOC_BYTES: u64 = 25 * 1024 * 1024;
const CACHE: usize = 300;
const DEPTH: usize = 12;
const SKIP_DIRS: &[&str] = &["node_modules", ".git", ".svn", ".hg", "__pycache__", "$recycle.bin", "system volume information", "appdata", ".cache", "library", ".trash", "binaries", "intermediate", "deriveddatacache"];
const OFF: &str = "Searching inside documents is off. It's in Settings, How Bob works: \"Read and search documents\".";
const NO_MEANING: &str = "\n(Meaning search isn't ready: the document index is empty or still being made, or the Memory slot's embedding model isn't on this computer.)";
/// queryVector: how long a search waits for the question's vector.
const MEANING_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

pub fn on(cfg: &Value) -> bool {
    cfg.get("docTools") == Some(&Value::Bool(true))
}

fn places_on(cfg: &Value) -> bool {
    cfg.get("docPlaces") == Some(&Value::Bool(true)) && on(cfg)
}

pub fn meaning_on(cfg: &Value) -> bool {
    on(cfg) && cfg.get("docMeaning") == Some(&Value::Bool(true))
}

/// terms: at most 8 lowercase words of 2 or more characters, a quote off either end.
pub fn terms(q: &str) -> Vec<String> {
    let low = q.to_lowercase();
    jsre::js(r"\s+", "").split(&low).filter_map(Result::ok).map(|w| {
        let w = w.strip_prefix(['"', '\'']).unwrap_or(w);
        w.strip_suffix(['"', '\'']).unwrap_or(w).to_string()
    }).filter(|w| js::len16(w) > 1).take(8).collect()
}

/// Words of documents read lately: path -> (size:mtime, words). Memory only, the oldest dropped first.
fn cache() -> &'static Mutex<(Vec<PathBuf>, HashMap<PathBuf, (String, String)>)> {
    static C: OnceLock<Mutex<(Vec<PathBuf>, HashMap<PathBuf, (String, String)>)>> = OnceLock::new();
    C.get_or_init(Default::default)
}

pub(super) fn stamp(meta: &std::fs::Metadata) -> String {
    let ms = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0);
    format!("{}:{}", meta.len(), ms)
}

/// wordsOf: a document's words, from the cache while the file is unchanged. As in Node, a fresh read gives the whole
/// text and the cache keeps its first 400,000 characters.
fn words_of(file: &Path, meta: &std::fs::Metadata) -> String {
    let key = stamp(meta);
    let mut c = cache().lock().unwrap();
    if let Some((k, t)) = c.1.get(file).cloned() {
        if k == key {
            c.0.retain(|f| f != file);
            c.0.push(file.to_path_buf());
            return t;
        }
    }
    let text = doc_text::doc_text(file).unwrap_or_default();
    c.0.retain(|f| f != file);
    c.0.push(file.to_path_buf());
    c.1.insert(file.to_path_buf(), (key, js::slice(&text, 400_000)));
    while c.0.len() > CACHE {
        let old = c.0.remove(0);
        c.1.remove(&old);
    }
    text
}

/// forgetWords: a document that changed is read again next time.
pub fn forget_words(file: &Path) {
    let mut c = cache().lock().unwrap();
    c.0.retain(|f| f != file);
    c.1.remove(file);
}

/// clearDocCache: "Read and search documents" switched off.
pub fn clear_cache() {
    let mut c = cache().lock().unwrap();
    c.0.clear();
    c.1.clear();
}

fn ext_of(f: &Path) -> String {
    doc_text::ext_of(&f.display().to_string())
}

/// obsidianText: a note as plain words.
pub fn obsidian_text(md: &str) -> String {
    let s = jsre::replace(r"^\x{FEFF}?---\r?\n[\s\S]*?\r?\n---\r?\n", "", md, "");
    let s = jsre::replace(r"!\[\[[^\]]*\]\]", "g", &s, "");
    let s = jsre::replace_js(r"\[\[([^\]|#]*)(?:#[^\]|]*)?\|([^\]]+)\]\]", "g", &s, "$2");
    let s = jsre::replace_js(r"\[\[([^\]|#]+)(?:#[^\]]*)?\]\]", "g", &s, "$1");
    jsre::replace_js(r"(^|\s)#([\p{L}\p{N}_/-]+)", "g", &s, "$1$2")
}

/// inVault: a note in one of the Obsidian vaults picked.
fn in_vault(cfg: &Value, file: &Path) -> bool {
    let vaults: Vec<PathBuf> = crate::config::clean_notes_folders(cfg.get("notesFolders")).iter().filter(|n| n["kind"] == "obsidian").filter_map(|n| n["path"].as_str().map(PathBuf::from)).collect();
    !vaults.is_empty() && jsre::test(r"\.(md|markdown)$", "i", &file.display().to_string()) && vaults.iter().any(|v| is_inside(v, file))
}

/// readWords: a file's words within the size limits ('' when too big or unreadable).
pub(super) fn read_words(cfg: &Value, file: &Path, meta: &std::fs::Metadata) -> String {
    let is_doc = DOC_EXT.contains(&ext_of(file).as_str());
    if meta.len() > if is_doc { DOC_BYTES.min(doc_text::MAX_DOC_BYTES) } else { TEXT_BYTES } {
        return String::new();
    }
    if is_doc {
        return words_of(file, meta);
    }
    let Ok(b) = std::fs::read(file) else { return String::new() };
    let text = String::from_utf8_lossy(&b).into_owned();
    if in_vault(cfg, file) { obsidian_text(&text) } else { text }
}

/// Where in a file a find is (placeOf): ("page", n), ("slide", n), ("sheet", name), ("paragraph", n) or ("line", n).
pub fn place_of(file: &Path, text: &str, word: &str, read_pdf: &dyn Fn(&Path) -> Option<Vec<String>>) -> Option<(&'static str, String)> {
    let w = word.to_lowercase();
    if w.is_empty() {
        return None;
    }
    let ext = ext_of(file);
    if ext == "pdf" {
        let pages = read_pdf(file)?;
        return pages.iter().position(|p| p.to_lowercase().contains(&w)).map(|i| ("page", (i + 1).to_string()));
    }
    let low: Vec<u16> = text.to_lowercase().encode_utf16().collect();
    let w16: Vec<u16> = w.encode_utf16().collect();
    let at = low.windows(w16.len()).position(|x| x == w16.as_slice())?;
    let units: Vec<u16> = text.encode_utf16().collect();
    let before = String::from_utf16_lossy(&units[..at.min(units.len())]);
    if ["pptx", "ppsx", "odp"].contains(&ext.as_str()) {
        let m = jsre::all(r"(?:^|\n)Slide (\d+)\n", "g", &before).pop()?;
        return Some(("slide", js::num_text(js::str_number(&m[1].clone()?.1))));
    }
    if ["xlsx", "xlsm", "ods"].contains(&ext.as_str()) {
        let m = jsre::all(r"(?:^|\n)(?:Sheet|Table): ([^\n]+)\n", "g", &before).pop()?;
        return Some(("sheet", js::slice(js::trim(&m[1].clone()?.1), 60)));
    }
    let lines: Vec<&str> = before.split('\n').collect();
    if DOC_EXT.contains(&ext.as_str()) {
        let n = lines[..lines.len() - 1].iter().filter(|l| !js::trim(l).is_empty()).count() + 1;
        return Some(("paragraph", n.to_string()));
    }
    Some(("line", lines.len().to_string()))
}

/// placeWords: "page 3", "line 12", "sheet Budget".
fn place_words(p: &(&str, String)) -> String {
    format!("{} {}", p.0, p.1)
}

/// snippet: about 200 characters from 60 before the first word found.
fn snippet(text: &str, first: &str) -> String {
    let s: Vec<u16> = js::squash_space(text).encode_utf16().collect();
    let low: Vec<u16> = String::from_utf16_lossy(&s).to_lowercase().encode_utf16().collect();
    let w: Vec<u16> = first.encode_utf16().collect();
    let found = if w.is_empty() { Some(0) } else { low.windows(w.len()).position(|x| x == w.as_slice()) };
    let i = found.map(|p| p.saturating_sub(60)).unwrap_or(0);
    let end = (i + 200).min(s.len());
    let body = String::from_utf16_lossy(&s[i.min(s.len())..end]);
    format!("{}{body}{}", if i > 0 { "\u{2026}" } else { "" }, if s.len() > i + 200 { "\u{2026}" } else { "" })
}

/// What a walk through folders came to: how many files it looked at, and why it stopped ("" when it got through).
pub(super) struct Walked {
    pub scanned: usize,
    pub stopped: &'static str,
}

/// walkFiles: every file of the wanted kinds in `roots`, folders and names in order, without hidden files, Office's
/// lock files, secret files and program folders. `visit` ends the walk by giving a reason.
pub(super) fn walk_files(secret: &dyn Fn(&Path) -> bool, roots: &[PathBuf], want: &[&str], files: usize, time: std::time::Duration, stop: &std::sync::atomic::AtomicBool, visit: &mut dyn FnMut(&Path, &std::fs::Metadata) -> Option<&'static str>) -> Walked {
    let start = Instant::now();
    let mut w = Walked { scanned: 0, stopped: "" };
    // The folders still to do, the next one last; each folder's own files and folders keep their order.
    let mut todo: Vec<(PathBuf, usize, bool)> = roots.iter().rev().map(|r| (r.clone(), 0, true)).collect();
    while let Some((path, depth, is_dir)) = todo.pop() {
        if stop.load(std::sync::atomic::Ordering::SeqCst) {
            w.stopped = "stopped";
        } else if w.scanned >= files {
            w.stopped = "files";
        } else if start.elapsed() > time {
            w.stopped = "time";
        }
        if !w.stopped.is_empty() {
            return w;
        }
        if !is_dir {
            w.scanned += 1;
            if let Some(why) = std::fs::metadata(&path).ok().and_then(|m| visit(&path, &m)) {
                w.stopped = why;
                return w;
            }
            continue;
        }
        if depth > DEPTH {
            continue;
        }
        let Ok(read) = std::fs::read_dir(&path) else { continue };
        let mut entries: Vec<std::fs::DirEntry> = read.flatten().collect();
        entries.sort_by_key(|e| std::cmp::Reverse(e.file_name()));
        for e in entries {
            let name = e.file_name().to_string_lossy().to_string();
            let full = path.join(&name);
            let Ok(ft) = e.file_type() else { continue };
            let take = if ft.is_dir() { !SKIP_DIRS.contains(&name.to_lowercase().as_str()) } else { ft.is_file() && want.contains(&ext_of(&full).as_str()) };
            if take && !name.starts_with('.') && !name.starts_with("~$") && !secret(&full) {
                todo.push((full, depth + 1, ft.is_dir()));
            }
        }
    }
    w
}

pub struct Hit {
    pub file: PathBuf,
    pub inside: bool,
    pub snippet: String,
    pub place: Option<(&'static str, String)>,
}

/// findInDocuments: (hits, files looked at, why it stopped).
pub fn find(env: &Env, roots: &[PathBuf], q: &str, kind: &str) -> Built<Result<(Vec<Hit>, usize, &'static str), String>> {
    let ts = terms(q);
    if ts.is_empty() {
        return Ok(Err("Give me a word or two to look for (at least 2 letters).".into()));
    }
    let want: Vec<&str> = match kind {
        "documents" => DOC_EXT.to_vec(),
        "text" => TEXT_EXT.to_vec(),
        _ => DOC_EXT.iter().chain(TEXT_EXT).copied().collect(),
    };
    let places = places_on(&env.cfg);
    let mut hits: Vec<Hit> = Vec::new();
    let read_pdf = |f: &Path| std::fs::read(f).ok().and_then(|b| doc_text::pdf_pages(&b).ok());
    let secret = |f: &Path| is_sensitive_in(&env.cfg, &env.home.config_file, f);
    let w = walk_files(&secret, roots, &want, MAX_FILES, MAX_TIME, &std::sync::atomic::AtomicBool::new(false), &mut |full, meta| {
        if hits.len() >= MAX_HITS {
            return Some("hits");
        }
        let name = full.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let fname = jsre::replace(r"[-_.]", "g", &name, " ");
        let text = read_words(&env.cfg, full, meta);
        let low = text.to_lowercase();
        if !ts.iter().all(|w| low.contains(w.as_str()) || fname.contains(w.as_str())) {
            return None;
        }
        let first = ts.iter().find(|w| low.contains(w.as_str()));
        let place = match first {
            Some(f) if places && hits.len() < 10 => place_of(full, &text, f, &read_pdf),
            _ => None,
        };
        hits.push(Hit { file: full.to_path_buf(), inside: first.is_some(), snippet: first.map(|f| snippet(&text, f)).unwrap_or_default(), place });
        None
    });
    Ok(Ok((hits, w.scanned, w.stopped)))
}

pub(super) fn read_roots(cfg: &Value) -> Vec<String> {
    cfg.get("readRoots").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(String::from).collect()
}

/// housekeeping.js docsByMeaning: the files whose words mean the most what `q` means. None when it can't be told:
/// the index is empty, or no embedding model answers in time (never in the Gaming session).
fn by_meaning(env: &Env, q: &str, roots: &[PathBuf], embed: Option<Box<super::meaning::Embed>>) -> Option<Vec<super::doc_index::Near>> {
    let data_dir = &env.home.data_dir;
    if !super::doc_index::has_pieces(data_dir) {
        return None;
    }
    let ask = super::meaning::as_query(&super::doc_index::model_of(data_dir), q);
    let e = embed?;
    let v = super::meaning::within(MEANING_WAIT, move || e(&[ask]).and_then(|mut v| v.pop()))?;
    let docs = super::doc_index::Docs { cfg: &env.cfg, config_file: &env.home.config_file, data_dir };
    Some(super::doc_index::search(&docs, &v, roots))
}

/// meaningHits: the meaning finds the word search didn't already give, with a snippet read from the file now.
fn meaning_rows(env: &Env, near: &[super::doc_index::Near], hits: &[Hit], kind: &str) -> String {
    let want: Option<&[&str]> = match kind {
        "documents" => Some(&DOC_EXT),
        "text" => Some(TEXT_EXT),
        _ => None,
    };
    let mut rows = Vec::new();
    for n in near {
        if hits.iter().any(|h| h.file == n.file) || want.is_some_and(|w| !w.contains(&ext_of(&n.file).as_str())) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&n.file) else { continue };
        let words: Vec<u16> = read_words(&env.cfg, &n.file, &meta).encode_utf16().skip(n.at).take(n.len).collect();
        let text = js::trim(&js::squash_space(&String::from_utf16_lossy(&words))).to_string();
        let said = if text.is_empty() { String::new() } else { format!("\n  {}{}", js::slice(&text, 200), if js::len16(&text) > 200 { "\u{2026}" } else { "" }) };
        rows.push(format!("{} ({}% alike){said}", js::ps(&n.file), js::round(n.score * 100.0)));
    }
    rows.join("\n")
}

/// findDocsTool's run.
pub fn run(env: &Env, args: &Value) -> Built<Result<String, String>> {
    let embed = if meaning_on(&env.cfg) { super::meaning::live(&env.cfg) } else { None };
    run_with(env, args, embed)
}

/// The same with the embedding model given (a fake in tests).
fn run_with(env: &Env, args: &Value, embed: Option<Box<super::meaning::Embed>>) -> Built<Result<String, String>> {
    if !on(&env.cfg) {
        return Ok(Ok(OFF.into()));
    }
    let all = read_roots(&env.cfg);
    let inn = env.cfg.get("innDir").and_then(Value::as_str).unwrap_or("");
    let mut roots: Vec<PathBuf> = all.iter().filter(|r| r.as_str() != inn).map(PathBuf::from).collect();
    let folder = args.get("folder").filter(|f| js::truthy(Some(f))).map(|f| js::string(Some(f)));
    if let Some(f) = &folder {
        if !js::is_abs(f) {
            return Ok(Err("Give the folder as a full path.".into()));
        }
        let f = js::resolve(Path::new(f));
        if !all.iter().any(|r| is_inside(Path::new(r), &f)) {
            return Ok(Err(format!("I'm not allowed to look in {}. I may read: {}", js::ps(&f), all.join("; "))));
        }
        if is_sensitive(env, &f)? {
            return Ok(Err("That folder holds keys or passwords, so it stays off-limits.".into()));
        }
        roots = vec![f];
    }
    if roots.is_empty() {
        return Ok(Ok("There are no folders of yours I may read on this computer (no Documents, Desktop or Downloads folder).".into()));
    }
    let words = js::string(args.get("words"));
    let kind = args.get("kind").filter(|k| js::truthy(Some(k))).map(|k| js::string(Some(k))).unwrap_or_else(|| "any".into());
    let (hits, scanned, stopped) = match find(env, &roots, &words, &kind)? {
        Ok(r) => r,
        Err(e) => return Ok(Err(e)),
    };
    let why = match stopped {
        "hits" => "I stopped at the first 30 finds.".to_string(),
        "files" => format!("I stopped after {MAX_FILES} files."),
        "time" => "I stopped after 25 seconds.".to_string(),
        _ => String::new(),
    };
    let count = format!("{scanned} {} looked at.", if scanned == 1 { "file" } else { "files" });
    let tail = [why, count].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    let found = if hits.is_empty() {
        format!("Nothing has all of \"{words}\". {tail}")
    } else {
        let rows: Vec<String> = hits.iter().map(|h| {
            let at = h.place.as_ref().map(|p| format!(" ({})", place_words(p))).unwrap_or_default();
            if h.inside { format!("{}{at}\n  {}", js::ps(&h.file), h.snippet) } else { format!("{} (in the name)", js::ps(&h.file)) }
        }).collect();
        let note = if hits.iter().any(|h| h.place.is_some()) { "\nWhen you name one of these files in your answer, keep its place right after the path, like \"(page 3)\", so a click opens it there." } else { "" };
        format!("{}\n\n{tail}{note}", rows.join("\n"))
    };
    if !meaning_on(&env.cfg) {
        return Ok(Ok(found));
    }
    Ok(Ok(match by_meaning(env, &words, &roots, embed) {
        None => format!("{found}{NO_MEANING}"),
        Some(near) => match meaning_rows(env, &near, &hits, &kind) {
            rows if rows.is_empty() => found,
            rows => format!("{found}\n\nClose in meaning (other words, same idea):\n{rows}"),
        },
    }))
}

pub fn summary(args: &Value) -> String {
    let folder = args.get("folder").filter(|f| js::truthy(Some(f))).map(|f| format!(" in {}", js::string(Some(f)))).unwrap_or_default();
    format!("search my documents for \"{}\"{folder}", js::string(args.get("words")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_cut_as_bob_cuts_them() {
        assert_eq!(terms("  \"Budget\" plan a 'q3' "), vec!["budget", "plan", "q3"]);
    }

    #[test]
    fn obsidian_notes_lose_their_marks() {
        let md = "---\ntags: x\n---\nSee [[Plan#Goals|the plan]] and [[Budget]] ![[pic.png]] #work done";
        assert_eq!(obsidian_text(md), "See the plan and Budget  work done");
    }

    #[test]
    fn places_name_the_slide_sheet_and_line() {
        let no_pdf = |_: &Path| None;
        assert_eq!(place_of(Path::new("/a/deck.pptx"), "Slide 1\nIntro\n\nSlide 2\nBudget here", "budget", &no_pdf), Some(("slide", "2".into())));
        assert_eq!(place_of(Path::new("/a/book.xlsx"), "Sheet: Money\nBudget\t3", "budget", &no_pdf), Some(("sheet", "Money".into())));
        assert_eq!(place_of(Path::new("/a/notes.txt"), "one\ntwo\nbudget", "budget", &no_pdf), Some(("line", "3".into())));
        assert_eq!(place_of(Path::new("/a/notes.docx"), "one\n\ntwo\nbudget", "budget", &no_pdf), Some(("paragraph", "3".into())));
    }

    #[test]
    fn a_snippet_starts_near_the_word() {
        let text = format!("{}budget line", "x ".repeat(50));
        let s = snippet(&text, "budget");
        assert!(s.starts_with('\u{2026}') && s.contains("budget line"));
    }
}
