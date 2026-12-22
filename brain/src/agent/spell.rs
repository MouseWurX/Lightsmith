//! check_spelling (Bob's spell.js), offline: the words of a document or a text that aren't in an English word list,
//! with suggestions, plus a few plain grammar slips (a word twice, "a" or "an" in the wrong place, "could of", a lone
//! "i"). It never changes the file.
//!
//! The word list (274,000 English words, British and American spellings: the npm package `word-list` by Sindre Sorhus,
//! MIT) comes once from the npm registry when the person presses Download at Settings, Tools, Spelling word list (about
//! 1 MB, checked by its sha256), and is kept in the engine folder. Without it only grammar is checked, and the answer
//! says so.

use super::jsre;
use super::{Built, Env};
use crate::js;
use crate::outside::{Cut, Fetch};
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

pub const OFF: &str = "Spelling and grammar is off. It can be turned on in Settings, Tools, Spelling and grammar.";
pub const VERSION: &str = "4.1.0";
const URL: &str = "https://registry.npmjs.org/word-list/-/word-list-4.1.0.tgz";
const SHA256: &str = "c0cd6e2a112392204960e9998d79347a8ae1571dab5e3fdbfa685ef5977faedb";
const MAX_DOWNLOAD: usize = 20 * 1024 * 1024;
const MAX_TEXT: usize = 2_000_000;
/// Findings shown at once; the answer says "80+" when there are more.
const MAX_ISSUES: usize = 80;

/// One-letter words and everyday short forms the list leaves out.
const SMALL: &[&str] = &["a", "i", "o", "ok", "okay", "tv", "pc", "id", "vs", "etc", "eg", "ie", "am", "pm", "email", "emails", "online", "offline", "website", "websites", "login", "app", "apps", "wifi", "smartphone", "laptop", "laptops", "username", "password", "passwords", "setup", "checkbox", "dropdown", "toolbar", "popup", "blog", "blogs", "podcast", "podcasts", "selfie", "emoji", "emojis", "hashtag", "download", "downloads", "upload", "uploads", "inbox", "chatbot", "ebook", "ebooks"];
const CONTRACTED: &[&str] = &["won't", "can't", "shan't", "ain't", "y'all", "o'clock", "ma'am", "let's"];

pub type Words = HashSet<String>;

fn list_file(agent_dir: &Path) -> PathBuf {
    agent_dir.join(format!("word-list-{VERSION}")).join("words.txt")
}

fn words_of(text: &str) -> Words {
    text.lines().map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).chain(SMALL.iter().map(|w| w.to_string())).collect()
}

/// The word list, read once and kept while its file stays the same; None when it isn't here.
fn load(agent_dir: &Path) -> Option<Arc<Words>> {
    type Kept = Option<(PathBuf, Option<std::time::SystemTime>, Arc<Words>)>;
    static KEPT: Mutex<Kept> = Mutex::new(None);
    let f = list_file(agent_dir);
    let at = std::fs::metadata(&f).ok()?.modified().ok();
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((file, when, words)) = kept.as_ref() {
        if *file == f && *when == at {
            return Some(words.clone());
        }
    }
    let words = Arc::new(words_of(&String::from_utf8_lossy(&std::fs::read(&f).ok()?)));
    *kept = Some((f, at, words.clone()));
    Some(words)
}

/// The files named in `want` (by their last part) out of a .tgz: gzip, then plain tar.
fn untgz(buf: &[u8], want: &[&str]) -> Option<Vec<(String, Vec<u8>)>> {
    if buf.len() < 18 || buf[..3] != [0x1f, 0x8b, 8] {
        return None;
    }
    let flags = buf[3];
    let mut at = 10;
    if flags & 4 != 0 {
        at += 2 + u16::from_le_bytes([*buf.get(at)?, *buf.get(at + 1)?]) as usize;
    }
    for bit in [8, 16] {
        if flags & bit != 0 {
            at += buf.get(at..)?.iter().position(|b| *b == 0)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    let tar = miniz_oxide::inflate::decompress_to_vec_with_limit(buf.get(at..buf.len() - 8)?, 200 * 1024 * 1024).ok()?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).split('\0').next().unwrap_or("").to_string();
    let (mut out, mut p) = (Vec::new(), 0);
    while p + 512 <= tar.len() && tar[p] != 0 {
        let head = &tar[p..p + 512];
        let size = usize::from_str_radix(text(&head[124..136]).trim(), 8).ok()?;
        let name = text(&head[..100]).rsplit('/').next().unwrap_or("").to_string();
        let body = tar.get(p + 512..(p + 512).checked_add(size)?)?;
        if (head[156] == b'0' || head[156] == 0) && want.contains(&name.as_str()) {
            out.push((name, body.to_vec()));
        }
        p += 512 + size.div_ceil(512) * 512;
    }
    Some(out)
}

/// Get the word list: fetched once, checked against its pinned sha256, unpacked into the engine folder.
pub fn get_word_list(agent_dir: &Path, fetch: &dyn Fetch) -> Result<(), String> {
    get_from(agent_dir, fetch, SHA256)
}

fn get_from(agent_dir: &Path, fetch: &dyn Fetch, sha: &str) -> Result<(), String> {
    let f = list_file(agent_dir);
    if f.exists() {
        return Ok(());
    }
    let o = fetch.open("GET", URL, &[("user-agent".into(), "Lightsmith".into())], &Cut::new()).map_err(|e| format!("The word list download failed ({e}). Press Download again."))?;
    if !(200..300).contains(&o.status) {
        return Err(format!("The word list download failed ({}). Press Download again.", o.status));
    }
    let mut buf = Vec::new();
    o.body.take(MAX_DOWNLOAD as u64 + 1).read_to_end(&mut buf).map_err(|e| format!("The word list download failed ({e}). Press Download again."))?;
    if buf.len() > MAX_DOWNLOAD {
        return Err("The word list download is far bigger than it should be. Stopped.".into());
    }
    if crate::hash::sha256_hex(&buf) != sha {
        return Err("The word list came through damaged (checksum didn't match). Press Download again.".into());
    }
    let files = untgz(&buf, &["words.txt", "license"]).unwrap_or_default();
    let file = |n: &str| files.iter().find(|x| x.0 == n).map(|x| x.1.as_slice());
    let words = file("words.txt").filter(|w| !w.is_empty()).ok_or("The word list download had no words in it.")?;
    let dir = f.parent().expect("a folder");
    let save = |name: &str, b: &[u8]| std::fs::write(dir.join(name), b).map_err(|e| format!("Couldn't save the word list ({e})."));
    std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't save the word list ({e})."))?;
    save("LICENSE.txt", file("license").unwrap_or(b"MIT, word-list by Sindre Sorhus"))?;
    // words.txt last and whole: its being there is what says the list is here.
    save("words.txt.part", words)?;
    std::fs::rename(dir.join("words.txt.part"), &f).map_err(|e| format!("Couldn't save the word list ({e})."))
}

/// Words one letter away (a letter dropped, two swapped, one changed or one added) that are in the list; those with
/// the same first letter first, then the closest in length.
fn suggest(word: &str, words: &Words, max: usize) -> Vec<String> {
    let w: Vec<char> = word.to_lowercase().chars().collect();
    let Some(first) = w.first().copied() else { return Vec::new() };
    let whole: String = w.iter().collect();
    let mut hits: Vec<String> = Vec::new();
    let mut add = |v: Vec<char>| {
        let s: String = v.into_iter().collect();
        if s != whole && words.contains(&s) && !hits.contains(&s) {
            hits.push(s);
        }
    };
    let with = |a: &[char], mid: &[char], b: &[char]| [a, mid, b].concat();
    for i in 0..=w.len() {
        if i < w.len() {
            add(with(&w[..i], &[], &w[i + 1..]));
        }
        if i + 1 < w.len() {
            add(with(&w[..i], &[w[i + 1], w[i]], &w[i + 2..]));
        }
        for c in 'a'..='z' {
            if i < w.len() {
                add(with(&w[..i], &[c], &w[i + 1..]));
            }
            add(with(&w[..i], &[c], &w[i..]));
        }
    }
    hits.sort_by_key(|h| (!h.starts_with(first), h.chars().count().abs_diff(w.len())));
    hits.truncate(max);
    hits
}

fn rx(cell: &'static OnceLock<Regex>, p: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(p).expect("a fixed pattern"))
}

macro_rules! re {
    ($p:expr) => {{
        static R: OnceLock<Regex> = OnceLock::new();
        rx(&R, $p)
    }};
}

/// The grammar slips on one line: (what, fix), kind by kind.
pub fn grammar_issues(line: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    // A word twice in a row (JavaScript's /\b(\w+)\s+\1\b/gi).
    let toks: Vec<regex::Match> = re!(r"[A-Za-z0-9_]+").find_iter(line).collect();
    let fine = re!(r"(?i)^(that|had|is|do|bye|no|yes|ha|very|so|knock|tut|bla|blah|chop|cha|ding|dong)$");
    let mut i = 0;
    while i + 1 < toks.len() {
        let (a, b) = (&toks[i], &toks[i + 1]);
        let gap = &line[a.end()..b.start()];
        if !gap.is_empty() && gap.chars().all(char::is_whitespace) && a.as_str().eq_ignore_ascii_case(b.as_str()) {
            if !fine.is_match(a.as_str()) {
                out.push((format!("\"{}\": the same word twice", &line[a.start()..b.end()]), a.as_str().into()));
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    for m in re!(r"(?i)(?-u:\b)(a|an)\s+([a-z][A-Za-z0-9_'-]*)").captures_iter(line) {
        let (art, next) = (m[1].to_lowercase(), &m[2]);
        if next.len() < 2 || re!(r"^[A-Z]{2,}$").is_match(next) {
            continue;
        }
        // "a university", "a one-off"; "an hour" (herb: American).
        let not_vowel = re!(r"(?i)^(uni|use|usu|uti|eu|ewe|one|once|ubiq|ufo|uk(?-u:\b)|us(?-u:\b))").is_match(next);
        let vowel = (re!(r"(?i)^[aeiou]").is_match(next) && !not_vowel) || re!(r"(?i)^(hour|honest|honou?r|heir|herb)").is_match(next);
        if art == "a" && vowel {
            out.push((format!("\"{}\": \"an\" goes before a vowel sound", &m[0]), format!("an {next}")));
        } else if art == "an" && !vowel {
            out.push((format!("\"{}\": \"a\" goes before a consonant sound", &m[0]), format!("a {next}")));
        }
    }
    for m in re!(r"(?i)(?-u:\b)(could|would|should|must|might)\s+of(?-u:\b)").captures_iter(line) {
        out.push((format!("\"{}\": should be \"{} have\"", &m[0], &m[1]), format!("{} have", &m[1])));
    }
    for _ in re!(r"(?i)(?-u:\b)alot(?-u:\b)").find_iter(line) {
        out.push(("\"alot\" is two words".into(), "a lot".into()));
    }
    for _ in jsre::all(r"(^|[^\w'])i(?=[\s,.!?;:]|'m|'ll|'ve|'d)", "g", line) {
        out.push(("a lone \"i\" is a capital I".into(), "I".into()));
    }
    for m in re!(r"[.!?]\s+([a-z])[A-Za-z0-9_]*").captures_iter(line) {
        // Not after "e.g." and other short forms.
        let at = m.get(0).expect("the match").start();
        let before: String = line[..at].chars().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect();
        if &line[at..at + 1] != "." || !re!(r"(?i)(e\.g|i\.e|etc|vs|approx|incl|no)$").is_match(&before) {
            out.push(("a sentence starts with a small letter".into(), m[1].to_uppercase()));
        }
    }
    let (b, n) = (line.as_bytes(), line.len());
    for i in 1..n.saturating_sub(1) {
        if b[i] == b',' && b[i - 1].is_ascii_alphabetic() && b[i + 1].is_ascii_alphabetic() {
            out.push(("no space after a comma".into(), ", ".into()));
        }
    }
    for m in re!(r"\S( {2,})").captures_iter(line) {
        if line[m.get(0).expect("the match").end()..].starts_with(|c: char| !c.is_whitespace()) {
            out.push(("two spaces between words".into(), " ".into()));
        }
    }
    out
}

#[derive(Debug, PartialEq)]
pub struct Issue {
    pub line: usize,
    pub what: String,
    pub fix: String,
}

/// Every matched piece turned into as many marks that are neither letters nor spaces, so places on the line stay the
/// same (Bob put spaces there, and then reported them as "two spaces between words").
fn blank(re: &Regex, s: &str) -> String {
    re.replace_all(s, |m: &regex::Captures| "\u{1}".repeat(m[0].chars().count())).into_owned()
}

/// Code, addresses, names and numbers are skipped; the rest is looked up.
pub fn check_text(text: &str, words: Option<&Words>, allow: &[String]) -> Vec<Issue> {
    let ok: HashSet<String> = allow.iter().map(|w| w.to_lowercase()).collect();
    let mut issues: Vec<Issue> = Vec::new();
    let mut in_code = false;
    for (i, line) in text.replace("\r\n", "\n").split('\n').enumerate() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        if issues.len() >= MAX_ISSUES {
            break;
        }
        let plain = blank(re!(r"`[^`]*`"), line);
        let plain = blank(re!(r"(?-u:\b)(?:https?://|www\.)\S+|\S+@\S+\.[A-Za-z0-9_]+"), &plain);
        for m in words.iter().flat_map(|_| re!(r"[A-Za-z][A-Za-z'’-]*[A-Za-z]|(?-u:\b)[A-Za-z](?-u:\b)").find_iter(&plain)) {
            let words = words.expect("a list");
            let w = m.as_str().replace('’', "'");
            // camelCase, ALL CAPS and code (a digit or _ on either side) aren't words to check.
            let joined = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit() || c == '_' || (!c.is_ascii() && c.is_alphabetic()));
            if w[1..].contains(|c: char| c.is_ascii_uppercase()) || joined(plain[..m.start()].chars().next_back()) || joined(plain[m.end()..].chars().next()) {
                continue;
            }
            // A capital in the middle of a sentence is a name.
            if w.starts_with(|c: char| c.is_ascii_uppercase()) {
                let before = re!(r"^\s*[-*#>0-9.]+\s*").replace(&plain[..m.start()], "").into_owned();
                if !(before.is_empty() || re!(r"[.!?]\s+$").is_match(&before)) {
                    continue;
                }
            }
            let low = w.to_lowercase();
            if ok.contains(&low) || CONTRACTED.contains(&low.as_str()) {
                continue;
            }
            for p in low.split('-') {
                let base = re!(r"'(s|d|m|ll|re|ve)$").replace(p, "").into_owned();
                let base = base.strip_suffix("n't").unwrap_or(&base).to_string();
                if base.is_empty() || words.contains(&base) || words.contains(&p.replace('\'', "")) || ok.contains(&base) {
                    continue;
                }
                issues.push(Issue { line: i + 1, what: format!("\"{p}\" isn't in the word list"), fix: suggest(p.split('\'').next().unwrap_or(p), words, 3).join(", ") });
            }
        }
        issues.extend(grammar_issues(&plain).into_iter().map(|(what, fix)| Issue { line: i + 1, what, fix }));
    }
    issues.truncate(MAX_ISSUES);
    issues
}

pub fn run(env: &Env, args: &Value, on: bool) -> Built<Result<String, String>> {
    use super::run_tools::{is_inside, is_sensitive};
    if !on {
        return Ok(Ok(OFF.into()));
    }
    let words = env.cfg.get("agentDir").and_then(Value::as_str).filter(|a| !a.is_empty()).and_then(|a| load(Path::new(a)));
    let mut body = js::string_or_empty(args.get("text"));
    if js::truthy(args.get("file")) {
        let given = js::string(args.get("file"));
        if !js::is_abs(&given) {
            return Ok(Ok("Give the full path to the file.".into()));
        }
        let f = js::resolve(Path::new(&given));
        let shown = js::ps(&f);
        if !super::run_tools::readable_roots(env)?.iter().any(|r| is_inside(r, &f)) {
            return Ok(Ok(format!("I'm not allowed to read {shown}.")));
        }
        if is_sensitive(env, &f)? {
            return Ok(Ok("That file holds keys or passwords, so it stays off-limits to me.".into()));
        }
        body = if super::doc_text::is_doc(&shown) {
            match super::doc_text::doc_text(&f) {
                Ok(t) => t,
                Err(e) => return Ok(Err(e.message)),
            }
        } else {
            match std::fs::read(&f) {
                Ok(b) => String::from_utf8_lossy(&b).into_owned(),
                Err(_) => return Ok(Err(format!("There's no file at {shown} that can be read."))),
            }
        };
    }
    if js::trim(&body).is_empty() {
        return Ok(Ok("There were no words to check.".into()));
    }
    let allow: Vec<String> = args.get("allow").and_then(Value::as_array).into_iter().flatten().map(|w| js::string(Some(w))).collect();
    let issues = check_text(&js::slice(&body, MAX_TEXT), words.as_deref(), &allow);
    let head = if words.is_some() { "" } else { "The word list isn't here yet (Settings, Tools, Spelling word list), so only grammar was checked.\n" };
    if issues.is_empty() {
        return Ok(Ok(format!("{head}No slips found{}.", if words.is_some() { "" } else { " in the grammar" })));
    }
    let n = issues.len();
    let list: Vec<String> = issues.iter().map(|x| format!("line {}: {}{}", x.line, x.what, if x.fix.is_empty() { String::new() } else { format!(" (maybe: {})", x.fix) })).collect();
    Ok(Ok(format!(
        "{head}{n}{} thing{} to look at:\n{}\nA word that's a name or a term the user uses may be right. Change the file only if the user asks.",
        if n >= MAX_ISSUES { "+" } else { "" },
        if n == 1 { "" } else { "s" },
        list.join("\n")
    )))
}

pub fn summary(args: &Value) -> String {
    let file = js::string_or_empty(args.get("file"));
    format!("spelling: {}", if file.is_empty() { "text" } else { file.rsplit(['/', '\\']).next().unwrap_or("") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::Opened;

    fn list(w: &str) -> Words {
        words_of(&w.replace(' ', "\n"))
    }

    #[test]
    fn words_are_looked_up_and_names_and_code_left_alone() {
        let w = list("the cat sat on mat well known it is he said wont do dog");
        let i = check_text("The caat sat on Zorblax's mat.\n```\nbrrkn\n```\nIt's a well-knwon `foo_brr` dog, see https://exmple.com/zz or v2beta.", Some(&w), &["see".into(), "or".into()]);
        let got: Vec<(usize, &str, &str)> = i.iter().map(|x| (x.line, x.what.as_str(), x.fix.as_str())).collect();
        assert_eq!(got, [(1, "\"caat\" isn't in the word list", "cat"), (5, "\"knwon\" isn't in the word list", "known")]);
        assert_eq!(suggest("teh", &list("the ten tech eh"), 3), ["the", "ten", "tech"]);
    }

    #[test]
    fn plain_grammar_slips() {
        let what = |s: &str| grammar_issues(s).into_iter().map(|x| x.1).collect::<Vec<_>>();
        assert_eq!(what("I saw the the dog that that man had had"), ["the"]);
        assert_eq!(what("a apple and an dog, a university, an hour, a FBI man"), ["an apple", "a dog"]);
        assert_eq!(what("I could of gone alot"), ["could have", "a lot"]);
        assert_eq!(what("so i went, e.g. here. then,there"), ["I", "T", ", "]);
        assert_eq!(what("two  spaces"), [" "]);
        assert!(what("All is well.").is_empty());
    }

    struct Web(Vec<u8>, u16);
    impl Fetch for Web {
        fn open(&self, _m: &str, url: &str, _h: &[(String, String)], _c: &Arc<Cut>) -> Result<Opened, String> {
            assert_eq!(url, URL);
            Ok(Opened { status: self.1, headers: vec![], body: Box::new(std::io::Cursor::new(self.0.clone())) })
        }
    }

    /// A .tgz of these files, stored rather than squeezed.
    fn tgz(files: &[(&str, &str)]) -> Vec<u8> {
        let mut tar = Vec::new();
        for (name, body) in files {
            let mut head = [0u8; 512];
            head[..name.len()].copy_from_slice(name.as_bytes());
            let size = format!("{:011o}", body.len());
            head[124..135].copy_from_slice(size.as_bytes());
            head[156] = b'0';
            tar.extend_from_slice(&head);
            tar.extend_from_slice(body.as_bytes());
            tar.resize(tar.len().div_ceil(512) * 512, 0);
        }
        tar.resize(tar.len() + 1024, 0);
        let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
        out.extend(miniz_oxide::deflate::compress_to_vec(&tar, 6));
        out.extend([0u8; 8]);
        out
    }

    #[test]
    fn the_word_list_is_kept_only_when_it_is_the_right_file() {
        let d = std::env::temp_dir().join(format!("ls-spell-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let good = tgz(&[("package/license", "MIT"), ("package/words.txt", "hello\nworld\n")]);
        assert!(get_word_list(&d, &Web(good.clone(), 200)).unwrap_err().contains("checksum"), "not the pinned file");
        assert!(get_word_list(&d, &Web(vec![], 503)).unwrap_err().contains("(503)"));
        assert!(load(&d).is_none());
        get_from(&d, &Web(good.clone(), 200), &crate::hash::sha256_hex(&good)).unwrap();
        let w = load(&d).unwrap();
        assert!(w.contains("world") && w.contains("email") && !w.contains("wrld"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
