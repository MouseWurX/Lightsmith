// A lesson set leaves the Lab as a zip: lab-lesson-jobs.js exportSet, with lab-build-scan.js scrub (the release's
// scrub rules) and zip.js writeZip. The zip is written here with the standard library alone (see `write_zip`).

use crate::agent::jsre;
use crate::js;
use crate::lab_jobs::{body, not_local, read_jsonl, slug_of};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

fn get<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    v.get(k)
}

/// lab-build-scan.js userName: the last part of the home folder.
pub(crate) fn user_name(m: &crate::Machine) -> String {
    m.home_dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The text of a RegExp source that matches `s` literally (Node's `replace(/[.*+?^${}()|[\]\\]/g, '\\$&')`).
pub(crate) fn esc(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if ".*+?^${}()|[]\\".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

/// lab-build-scan.js scrub: each rule's hits replaced by a stand-in, with what changed and how often. Node behaviour
/// kept: the user folder rule wants one slash between "Users" (or "home") and the name, so a Windows path inside JSON
/// text (where each backslash is written twice) is not caught by it.
pub(crate) fn scrub(text: &str, user: &str) -> (String, Vec<(String, usize)>) {
    let mut s = text.to_string();
    let mut changes: Vec<(String, usize)> = vec![];
    let mut swap = |src: &str, flags: &str, to: &str, js_pattern: bool, what: String| {
        let n = jsre::all(src, flags, &s).len();
        if n > 0 {
            s = if js_pattern { jsre::replace_js(src, flags, &s, to) } else { jsre::replace(src, flags, &s, to) };
            changes.push((what, n));
        }
    };
    if user.chars().count() > 2 {
        // (m) => m.replace(/[\\/].*$/, (x) => x[0] + 'you'): the word before the name and its slash stay.
        swap(&format!("((?:Users|home)[\\\\/]){}\\b", esc(user)), "gi", "$1you", true, "your user folder to \"you\"".into());
    }
    let lan = "192.168.0.10";
    swap("\\b192\\.168\\.\\d{1,3}\\.\\d{1,3}\\b", "g", lan, false, format!("home-network addresses to {lan}"));
    swap("\\b100\\.(?:6[4-9]|[7-9]\\d|1[01]\\d|12[0-7])\\.\\d{1,3}\\.\\d{1,3}\\b", "g", "100.64.0.1", false, "Tailscale addresses to 100.64.0.1".into());
    let mail = "you@example.com";
    swap("\\b[\\w.+-]+@[\\w-]+\\.[\\w.-]+\\b", "g", mail, false, format!("e-mail addresses to {mail}"));
    swap("\\b(?:sk|hf|ghp|gho|github_pat|xox[abp]|AKIA|AIza|rpa)_?[A-Za-z0-9_-]{16,}\\b", "g", "[key removed]", false, "keys and tokens removed".into());
    (s, changes)
}

// ---------------------------------------------------------------- the zip

/// CRC-32 (the zip and zlib one, reflected 0xEDB88320).
fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// zip.js dosTime: the local time as the zip writes it (two seconds a step, 1980 at the earliest).
fn dos_time(ms: f64, offset_min: i64) -> (u16, u16) {
    let iso = js::iso_time(ms + offset_min as f64 * 60_000.0);
    let n = |a: usize, b: usize| iso.get(a..b).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
    let (y, mo, d, h, mi, se) = (n(0, 4), n(5, 7), n(8, 10), n(11, 13), n(14, 16), n(17, 19));
    let t = (h << 11) | (mi << 5) | (se / 2);
    let day = ((y.max(1980) - 1980) << 9) | (mo << 5) | d;
    (t as u16, day as u16)
}

/// zip.js writeZip for files made in memory, through a `.part` file that must not be there yet. Each entry is stored
/// as it is (method 0). Node deflates an entry over 64 bytes when that makes it smaller; the standard library has no
/// deflate, and a stored entry is read the same by every zip reader, so the archive is bigger but holds the same files.
pub(crate) fn write_zip(zip: &Path, entries: &[(&str, Vec<u8>)], when: (u16, u16)) -> std::io::Result<()> {
    if zip.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{} already exists.", zip.display())));
    }
    let tmp = PathBuf::from(format!("{}.part", zip.display()));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let res = (|| -> std::io::Result<()> {
        let (t, day) = when;
        let mut out: Vec<u8> = vec![];
        let mut central: Vec<u8> = vec![];
        for (name, raw) in entries {
            let nb = name.as_bytes();
            let crc = crc32(raw);
            let at = out.len() as u32;
            let le16 = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_le_bytes());
            let le32 = |v: &mut Vec<u8>, x: u32| v.extend_from_slice(&x.to_le_bytes());
            le32(&mut out, 0x0403_4b50);
            for x in [20u16, 0x0800, 0, t, day] {
                le16(&mut out, x);
            }
            for x in [crc, raw.len() as u32, raw.len() as u32] {
                le32(&mut out, x);
            }
            le16(&mut out, nb.len() as u16);
            le16(&mut out, 0);
            out.extend_from_slice(nb);
            out.extend_from_slice(raw);
            le32(&mut central, 0x0201_4b50);
            for x in [20u16, 20, 0x0800, 0, t, day] {
                le16(&mut central, x);
            }
            for x in [crc, raw.len() as u32, raw.len() as u32] {
                le32(&mut central, x);
            }
            for x in [nb.len() as u16, 0, 0, 0, 0] {
                le16(&mut central, x);
            }
            le32(&mut central, 0);
            le32(&mut central, at);
            central.extend_from_slice(nb);
        }
        let cd_start = out.len() as u32;
        let cd_len = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_len.to_le_bytes());
        out.extend_from_slice(&cd_start.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        f.write_all(&out)?;
        f.sync_all()
    })();
    drop(f);
    match res.and_then(|_| std::fs::rename(&tmp, zip)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

// ---------------------------------------------------------------- the route

/// The lesson as it is scrubbed: `{ ...l, source: l.source ? { name: path.basename(l.source.name || ''), at } : undefined }`
/// (a source key keeps its place; one that is empty, or `at` when there's none, is left out as JSON.stringify does).
fn export_shape(l: &Value) -> Value {
    let Value::Object(o) = l else { return l.clone() };
    let mut out = Map::new();
    let src = o.get("source").filter(|s| js::truthy(Some(s)));
    for (k, v) in o {
        if k == "source" {
            if let Some(s) = src {
                let mut x = Map::new();
                x.insert("name".into(), json!(crate::lab_plans::basename(&js::string_or_empty(s.get("name").filter(|n| js::truthy(Some(n)))))));
                if let Some(at) = s.get("at") {
                    x.insert("at".into(), at.clone());
                }
                out.insert(k.clone(), Value::Object(x));
            }
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    if src.is_none() {
        out.remove("source");
    }
    Value::Object(out)
}

/// POST /api/lab/set/export: lab-lesson-jobs.js exportSet. The release's scrub rules run over each lesson and what
/// changed is answered; `check` answers that alone. Otherwise `<id>-lessons.zip` goes in the folder picked, with
/// lessons.jsonl, README.txt and skills.json in it, and never over a zip already there.
pub fn set_export(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let cfg = b.cfg();
    let want = slug_of(Some(&json!(js::string_or_empty(get(&bd, "id")))));
    let Some(set) = crate::lab::lesson_sets(&cfg).into_iter().find(|s| s["id"] == want.as_str()) else {
        return Reply::err(400, "That lesson set isn't here any more.");
    };
    let all = read_jsonl(Path::new(set["file"].as_str().unwrap_or("")));
    let user = user_name(&b.machine);
    let mut changes: Vec<(String, usize)> = vec![];
    let mut lines: Vec<String> = vec![];
    for l in &all {
        let (text, c) = scrub(&crate::saving::compact(&export_shape(l)), &user);
        for (w, n) in c {
            match changes.iter_mut().find(|x| x.0 == w) {
                Some(x) => x.1 += n,
                None => changes.push((w, n)),
            }
        }
        lines.push(text);
    }
    let what: Vec<Value> = changes.iter().map(|(w, n)| json!({ "what": w, "n": n })).collect();
    if get(&bd, "check") == Some(&json!(true)) {
        return Reply::ok(json!({ "lessons": all.len(), "changes": what }));
    }
    let folder = js::string_or_empty(get(&bd, "folder"));
    if folder.is_empty() || !js::exists(Path::new(&folder)) || !js::is_dir(Path::new(&folder)) {
        return Reply::err(400, "Pick the folder to save the zip in.");
    }
    let id = js::string(set.get("id"));
    let zip = js::resolve(Path::new(&folder)).join(format!("{id}-lessons.zip"));
    if js::exists(&zip) {
        return Reply::err(400, &format!("There's already a {id}-lessons.zip in that folder. Move it first."));
    }
    let now = js::now_ms();
    let name = js::string(set.get("name"));
    let readme = [
        format!("{name}: a lesson set built in Bob's Computer Science Lab from the owner's own files."),
        String::new(),
        format!("{} lessons. Each line of lessons.jsonl is one lesson: a message, the assistant's answer (and the tools it used), the lesson's skill (\"job\") and kind.", all.len()),
        "Names, addresses and e-mails were replaced before this file was written; check it yourself before you share it, it is your material.".into(),
        String::new(),
        format!("Made {} with Bob (https://github.com/MouseWurX/Bob).", &js::iso_time(now)[..10]),
    ]
    .join("\n");
    // { name, skills, kinds, lessons, teacher }: a key whose value is undefined is left out, as JSON.stringify does.
    let mut skills = Map::new();
    skills.insert("name".into(), set["name"].clone());
    for k in ["skills", "kinds"] {
        if let Some(v) = set.get(k) {
            skills.insert(k.into(), v.clone());
        }
    }
    skills.insert("lessons".into(), json!(all.len()));
    if let Some(v) = set.get("teacher") {
        skills.insert("teacher".into(), v.clone());
    }
    let entries = [
        ("lessons.jsonl", (lines.join("\n") + "\n").into_bytes()),
        ("README.txt", readme.into_bytes()),
        ("skills.json", crate::saving::spaced(&Value::Object(skills), 1).into_bytes()),
    ];
    let when = dos_time(now, (b.machine.local_offset)(now as i64));
    if let Err(e) = write_zip(&zip, &entries, when) {
        return Reply::err(400, &e.to_string());
    }
    Reply::ok(json!({ "file": b.machine.path_text(&zip), "lessons": all.len(), "changes": what }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scrub_rules() {
        let (t, c) = scrub("see /home/Pat/x and /HOME/pat/y, mail a.b@ex.org at 192.168.1.20 or 100.100.1.2, key hf_abcdefghijklmnopqrstu", "pat");
        assert_eq!(t, "see /home/you/x and /HOME/you/y, mail you@example.com at 192.168.0.10 or 100.64.0.1, key [key removed]");
        assert_eq!(
            c,
            [
                ("your user folder to \"you\"".to_string(), 2),
                ("home-network addresses to 192.168.0.10".into(), 1),
                ("Tailscale addresses to 100.64.0.1".into(), 1),
                ("e-mail addresses to you@example.com".into(), 1),
                ("keys and tokens removed".into(), 1)
            ]
        );
        // A short name is no rule; a doubled backslash (JSON text) is not caught, as in Node.
        assert_eq!(scrub("/home/al/x", "al").1, []);
        assert_eq!(scrub("C:\\\\Users\\\\pat\\\\x", "pat").1, []);
        assert_eq!(scrub("100.200.1.1", "").1, []);
    }

    #[test]
    fn crc_and_dos_time() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
        // 2026-03-04 05:06:08 local, and before 1980.
        assert_eq!(dos_time(1_772_600_768_000.0, 0), ((5 << 11) | (6 << 5) | 4, ((2026 - 1980) << 9) | (3 << 5) | 4));
        assert_eq!(dos_time(0.0, 0).1, 1 << 5 | 1);
    }

    #[test]
    fn the_source_kept_short() {
        let l = json!({ "idea": "a", "source": { "name": "/x/y/notes.md", "at": 3, "more": 1 }, "job": "j" });
        assert_eq!(crate::saving::compact(&export_shape(&l)), r#"{"idea":"a","source":{"name":"notes.md","at":3},"job":"j"}"#);
        let l = json!({ "idea": "a", "source": null, "job": "j" });
        assert_eq!(crate::saving::compact(&export_shape(&l)), r#"{"idea":"a","job":"j"}"#);
        let l = json!({ "source": { "at": 1 } });
        assert_eq!(crate::saving::compact(&export_shape(&l)), r#"{"source":{"name":"","at":1}}"#);
    }
}
