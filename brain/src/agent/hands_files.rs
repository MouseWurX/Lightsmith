// The Files Hand as tools (hands.js file_hands and undo_files, hands-files.js): every job is planned first, row by row,
// shown on a card the person ticks, then done; nothing is overwritten, and every job goes in a journal so it can be
// undone. Bob works only inside the folders ticked for Hands, never in read-only folders, his own settings or secret
// files.
//
// Ported: move, copy, rename (one or many), tidy (one file to sort), recycle (into the inn's trash, as Node does when
// it isn't Bob's desktop window), and Undo. Refused by name: zip and unzip (zip.js), delete for good, the gap
// actions (make_folder, read_only, writable, print), tidy with more than one file (the order the system lists a
// folder in decides the rows' order), the Recycle Bin itself (Windows, or a desktop trash set in the settings), and a
// step the system refuses (Node's error names the system's code).

use super::{jsre, unsupported, Built, Env};
use crate::hands::{self, Cx};
use crate::js;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The tools this module runs.
pub fn is_files_tool(name: &str) -> bool {
    matches!(name, "file_hands" | "undo_files" | "sort_files")
}

/// The OK card's group (Allow all covers the rest of the job's file jobs).
pub const GROUP: &str = "files";

const MAX_ROWS: usize = 500;
const ACTIONS: &[&str] = &["move", "copy", "rename", "tidy", "zip", "unzip", "recycle", "delete"];
const GAP_ACTIONS: &[(&str, &str)] = &[("make_folder", "makeFolders"), ("read_only", "readOnlyFiles"), ("writable", "readOnlyFiles"), ("print", "printFiles")];

/// hands-files.js KINDS: where tidy sorts things.
const KINDS: &[(&str, &[&str])] = &[
    ("Pictures", &[".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".tif", ".tiff", ".heic", ".svg", ".ico", ".psd", ".kra", ".xcf"]),
    ("Videos", &[".mp4", ".mkv", ".mov", ".avi", ".webm", ".wmv", ".m4v"]),
    ("Music", &[".mp3", ".wav", ".flac", ".ogg", ".m4a", ".aac", ".wma"]),
    ("Documents", &[".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".odt", ".ods", ".odp", ".rtf", ".txt", ".md", ".csv", ".epub"]),
    ("Archives", &[".zip", ".7z", ".rar", ".tar", ".gz", ".tgz", ".bz2", ".xz"]),
    ("Installers", &[".exe", ".msi", ".msix", ".appx", ".apk", ".aab"]),
    ("3D and models", &[".blend", ".fbx", ".obj", ".glb", ".gltf", ".stl", ".gguf", ".safetensors"]),
    ("Code", &[".js", ".ts", ".py", ".json", ".html", ".css", ".c", ".cpp", ".h", ".rs", ".java", ".kt", ".cs", ".ps1", ".bat", ".cmd", ".sh"]),
];

fn os_key(env: &Env) -> &'static str {
    match env.os {
        super::Os::Win => "win",
        super::Os::Mac => "mac",
        super::Os::Linux => "linux",
    }
}

fn cx<'a>(env: &'a Env, m: &'a crate::Machine) -> Cx<'a> {
    Cx { cfg: &env.cfg, m, config_file: env.home.config_file.clone() }
}

fn cfg_s(env: &Env, k: &str) -> String {
    env.cfg.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// path.extname as Node's posix rules give it (the last dot of the last part, not a leading one).
pub(crate) fn extname_of(p: &str) -> String {
    extname(p)
}

fn extname(p: &str) -> String {
    let base = p.rsplit(['/', '\\']).next().unwrap_or("");
    let lead = base.len() - base.trim_start_matches('.').len();
    match base[lead..].rfind('.') {
        Some(i) => base[lead + i..].to_string(),
        None => String::new(),
    }
}

/// path.parse's name and ext of the last part.
fn name_ext(p: &Path) -> (String, String) {
    let base = p.file_name().map(|b| b.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = extname(&base);
    (base[..base.len() - ext.len()].to_string(), ext)
}

/// freeName: the path, or "name (2).ext" and on, the first that isn't there.
fn free_name(p: &Path) -> Result<PathBuf, String> {
    if !p.exists() {
        return Ok(p.to_path_buf());
    }
    let (name, ext) = name_ext(p);
    let dir = p.parent().unwrap_or(Path::new(""));
    for n in 2..1000 {
        let c = dir.join(format!("{name} ({n}){ext}"));
        if !c.exists() {
            return Ok(c);
        }
    }
    Err("Too many files with that name already.".into())
}

fn base_of(p: &Path) -> String {
    p.file_name().map(|b| b.to_string_lossy().into_owned()).unwrap_or_default()
}

fn kind_of(file: &str) -> &'static str {
    let ext = extname(file).to_lowercase();
    KINDS.iter().find(|(_, e)| e.contains(&ext.as_str())).map(|(k, _)| *k).unwrap_or("")
}

/// The ticked folders that Bob may work in (handsRoots).
fn roots(env: &Env, m: &crate::Machine) -> Vec<String> {
    hands::hands_roots(&cx(env, m))
}

/// folder-offer.js FOLDER_REFUSED: the words the Files and Office Hands refuse a folder with.
pub const FOLDER_REFUSED: &str = r"^(?:I can only (?:work with files|save) in:|No folders are ticked for the Files Hand)";

/// The ticked folders, the read-only ones and Bob's data folder (the offer never names those), for refused_folder.
pub fn offer_roots(env: &Env, m: &crate::Machine) -> (Vec<String>, Vec<String>) {
    let mut never = hands::read_only_roots(&env.cfg);
    let data = cfg_s(env, "dataDir");
    if !data.is_empty() {
        never.push(data);
    }
    (roots(env, m), never)
}

/// folder-offer.js refusedFolder: the folder to offer, the nearest folder that exists above (or at) the first full
/// path in the call that isn't inside a ticked folder. Never a drive or the top of the disk, never a folder Bob may not
/// have (his own, the read-only ones). "" when there is none.
pub fn refused_folder(args: &Value, roots: &[String], never: &[String], exists: &dyn Fn(&str) -> bool) -> String {
    fn walk(v: &Value, d: usize, out: &mut Vec<String>) {
        if d > 2 {
            return;
        }
        match v {
            Value::String(s) => out.push(js::trim(s).to_string()),
            Value::Array(a) => a.iter().for_each(|x| walk(x, d + 1, out)),
            Value::Object(o) => o.values().for_each(|x| walk(x, d + 1, out)),
            _ => {}
        }
    }
    let is_abs = |p: &str| jsre::test(r"^[A-Za-z]:[\\/]", "", p) || p.starts_with('/') || p.starts_with("\\\\");
    let norm = |p: &str| jsre::replace(r"[\\/]+$", "", &js::ps(&js::resolve(Path::new(p))), "").to_lowercase();
    let inside = |list: &[String], p: &str| {
        let b = norm(p);
        list.iter().any(|r| {
            let a = norm(r);
            b == a || b.starts_with(&format!("{a}{}", std::path::MAIN_SEPARATOR)) || b.starts_with(&format!("{a}\\")) || b.starts_with(&format!("{a}/"))
        })
    };
    let mut vals = Vec::new();
    walk(args, 0, &mut vals);
    for v in vals {
        if v.is_empty() || js::len16(&v) > 400 || !is_abs(&v) || inside(roots, &v) {
            continue;
        }
        let mut f = jsre::replace(r"[\\/]+$", "", &v, "");
        for _ in 0..40 {
            if f.is_empty() || exists(&f) {
                break;
            }
            match Path::new(&f).parent() {
                Some(up) if !up.as_os_str().is_empty() => f = js::ps(up),
                _ => {
                    f = String::new();
                    break;
                }
            }
        }
        // The top of a disk: "/" (trimmed to "" above), "C:\\" or "C:".
        if f.is_empty() || Path::new(&f).parent().is_none() || jsre::test(r"^[A-Za-z]:[\\/]?$", "", &f) {
            continue;
        }
        if inside(never, &f) {
            continue;
        }
        return f;
    }
    String::new()
}

/// hands-files.js shortPath: ~ is the home folder; a short name that exists in exactly one ticked folder is that one.
fn short_path(env: &Env, m: &crate::Machine, p: &str, must_exist: bool) -> String {
    let s = js::trim(p);
    if s == "~" || s.starts_with("~/") || s.starts_with("~\\") {
        let rest = s[1..].trim_start_matches(['/', '\\']);
        return js::ps(&js::join(Path::new(&env.home_dir), &[rest]));
    }
    if js::is_abs(s) || jsre::test(r"^[a-zA-Z]:[\\/]", "", s) || !must_exist {
        return s.to_string();
    }
    let hits: Vec<PathBuf> = roots(env, m).iter().map(|r| js::join(Path::new(r), &[s])).filter(|f| f.exists()).collect();
    if hits.len() == 1 {
        js::ps(&hits[0])
    } else {
        s.to_string()
    }
}

/// hands-files.js guardPath: a plain reason when Bob may not touch this path with the Files Hand.
pub(crate) fn guard(env: &Env, m: &crate::Machine, p: Option<&Value>, must_exist: bool, what: &str) -> Result<PathBuf, String> {
    let Some(Value::String(p)) = p.filter(|v| js::truthy(Some(v))) else { return Err("A full path is needed.".into()) };
    let p = short_path(env, m, p, must_exist);
    if !js::is_abs(&p) && !jsre::test(r"^[a-zA-Z]:[\\/]", "", &p) {
        return Err(format!("Please give a full path, like C:\\Users\\you\\Downloads\\file.zip (got \"{p}\")."));
    }
    let full = js::resolve(Path::new(&p));
    let fs_ = js::ps(&full);
    let c = cx(env, m);
    if hands::is_sensitive(&c, &fs_) {
        return Err("That holds keys or passwords, so it stays off-limits to me.".into());
    }
    let settings = cfg_s(env, "settingsFile");
    if !settings.is_empty() && js::resolve(Path::new(&settings)) == full {
        return Err("That's my own settings file, which I can't change.".into());
    }
    let mut ro = hands::read_only_roots(&env.cfg);
    ro.push(js::ps(&m.app_dir));
    ro.push(cfg_s(env, "dataDir"));
    ro.retain(|r| !r.is_empty());
    if hands::inside_any(m, &ro, &fs_) {
        return Err(format!("{fs_} is read-only for me."));
    }
    let low = fs_.to_lowercase();
    let lead = low.trim_end_matches(['/', '\\']).to_string();
    let own = [cfg_s(env, "agentDir"), cfg_s(env, "dataDir")];
    if own.iter().filter(|d| !d.is_empty()).map(|d| js::ps(&js::resolve(Path::new(d))).to_lowercase()).any(|d| d == low || d.starts_with(&format!("{lead}{}", std::path::MAIN_SEPARATOR))) {
        return Err(format!("{fs_} is my own working folder (or holds it), so I don't move, rename or recycle it. To make a new folder, give its full path as the \"to\" of a move or copy."));
    }
    let r = roots(env, m);
    if !hands::inside_any(m, &r, &fs_) {
        return Err(if r.is_empty() { "No folders are ticked for the Files Hand yet. Tick some in Settings, Hands.".into() } else { format!("I can only work with files in: {}. You can tick more folders in Settings, Hands.", r.join("; ")) });
    }
    if must_exist && !full.exists() {
        return Err(format!("{} doesn't exist.", if what == "that" { fs_.clone() } else { what.to_string() }));
    }
    Ok(full)
}

/// secretsInside: files with keys or passwords in a folder (stops after 20000 entries or the fourth find).
fn secrets_inside(env: &Env, m: &crate::Machine, dir: &Path) -> usize {
    let c = cx(env, m);
    let mut found = 0usize;
    let mut seen = 0usize;
    fn walk(c: &Cx, d: &Path, seen: &mut usize, found: &mut usize) {
        let Ok(list) = std::fs::read_dir(d) else { return };
        for e in list.flatten() {
            *seen += 1;
            if *seen > 20000 || *found > 3 {
                return;
            }
            let p = e.path();
            let link = e.file_type().is_ok_and(|t| t.is_symlink());
            if hands::is_sensitive(c, &js::ps(&p)) {
                *found += 1;
            } else if !link && e.file_type().is_ok_and(|t| t.is_dir()) {
                walk(c, &p, seen, found);
            }
        }
    }
    walk(&c, dir, &mut seen, &mut found);
    found
}

fn list_arg(v: Option<&Value>) -> Vec<String> {
    js::concat_list(v).into_iter().filter_map(|x| x.as_str().filter(|s| !js::trim(s).is_empty()).map(str::to_string)).collect()
}

fn mb(b: u64) -> String {
    let b = b as f64;
    if b >= 1e9 {
        format!("{} GB", crate::everyday::to_fixed(b / 1e9, 1))
    } else if b >= 1e6 {
        format!("{} MB", crate::everyday::to_fixed(b / 1e6, 1))
    } else {
        format!("{} KB", js::round(b / 1e3).max(1.0))
    }
}

fn size_of(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// One row of a plan: what happens to one file.
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub id: String,
    pub op: String,
    pub from: String,
    pub to: String,
    pub note: String,
    pub blocked: String,
    /// read_only and writable: whether the row makes the file read-only (not on the card).
    pub ro: bool,
    /// zip: the things that go in (not on the card).
    pub sources: Vec<String>,
}

/// A planned file job (planFiles, or sort-library.js planSort).
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub action: String,
    pub label: String,
    pub rows: Vec<Row>,
    /// Sort and rename: folders a move leaves empty are removed, up to (not including) these.
    pub prune: Vec<String>,
    /// Sort and rename: files left for the next card, files already named right, and a folder too big to look at whole.
    pub more: usize,
    pub fine: usize,
    pub cut: bool,
}

impl Plan {
    /// planCard: what the OK card shows.
    pub fn card(&self) -> Value {
        let ok = self.rows.iter().filter(|r| r.blocked.is_empty()).count();
        let n = self.rows.len();
        let tail = match self.action.as_str() {
            "delete" => "This skips the Recycle Bin and can't be undone.",
            "print" => "Printing can't be undone.",
            _ => "Nothing is overwritten, and you can undo it.",
        };
        let text = format!("{}{}. {tail}", self.label, if n > 1 { format!(" ({ok} of {n} can go)") } else { String::new() });
        json!({ "text": text, "plan": self.rows.iter().map(|r| json!({ "id": r.id, "op": r.op, "from": r.from, "to": r.to, "note": r.note, "blocked": r.blocked })).collect::<Vec<_>>() })
    }
}

struct Rows {
    rows: Vec<Row>,
    taken: HashSet<String>,
}

impl Rows {
    fn push(&mut self, op: &str, from: &str, to: &str, note: &str, blocked: &str) -> Result<(), String> {
        if self.rows.len() >= MAX_ROWS {
            return Err(format!("That is more than {MAX_ROWS} files in one go. Please split it up."));
        }
        self.rows.push(Row { id: (self.rows.len() + 1).to_string(), op: op.into(), from: from.into(), to: to.into(), note: note.into(), blocked: blocked.into(), ..Default::default() });
        Ok(())
    }
    /// target: a name already used, on the drive or by an earlier row.
    fn target(&mut self, to: &Path) -> String {
        if to.exists() {
            return "Something with that name is already there (nothing is overwritten).".into();
        }
        let key = js::ps(to).to_lowercase();
        if self.taken.contains(&key) {
            return "Two files would get the same name.".into();
        }
        self.taken.insert(key);
        String::new()
    }
}

/// The settings' file actions (fileActions): the gap actions only while their switches are on.
fn file_actions(env: &Env) -> Vec<String> {
    let mut out: Vec<String> = ACTIONS.iter().map(|a| a.to_string()).collect();
    out.extend(GAP_ACTIONS.iter().filter(|(_, k)| super::self_help::tool_on(&env.cfg, k)).map(|(a, _)| a.to_string()));
    out
}

/// BAD_NAME, as JavaScript's /i reads it.
fn bad_name(n: &str) -> bool {
    jsre::test(r#"[<>:"/\\|?*\x00-\x1f]|^\s|\s$|^\.+$|^(con|prn|aux|nul|com\d|lpt\d)(\.|$)"#, "i", n)
}

/// hands-files.js planFiles: what would happen, row by row. Nothing changes here. Err is the plain reason Node throws.
pub fn plan_files(env: &Env, m: &crate::Machine, args: &Value, now: i64) -> Built<Result<Plan, String>> {
    let action = args.get("action").map(|v| js::string(Some(v))).filter(|_| js::truthy(args.get("action"))).unwrap_or_default();
    if let Some((_, k)) = GAP_ACTIONS.iter().find(|(a, _)| *a == action) {
        if !super::self_help::tool_on(&env.cfg, k) {
            return Ok(Err(format!("That's off: \"{action}\" needs its switch in Settings, How Bob works, \u{1F9F0} More tools. Nothing was done; say so in one line. Never use another file action to fake it.")));
        }
    }
    let acts = file_actions(env);
    if !acts.contains(&action) {
        return Ok(Err(format!("Unknown file action. Use one of: {}.", acts.join(", "))));
    }
    let mut rows = Rows { rows: Vec::new(), taken: HashSet::new() };
    macro_rules! tryr {
        ($e:expr) => {
            match $e {
                Ok(v) => v,
                Err(e) => return Ok(Err(e)),
            }
        };
    }
    let secret_note = |p: &Path| if p.is_dir() && secrets_inside(env, m, p) > 0 { "This folder holds files with keys or passwords, so I leave it alone." } else { "" };
    match action.as_str() {
        "move" | "copy" => {
            let dest = tryr!(guard(env, m, args.get("to"), false, "The destination folder"));
            if dest.exists() && !dest.is_dir() {
                return Ok(Err(format!("{} is a file, not a folder.", js::ps(&dest))));
            }
            let from = list_arg(args.get("paths"));
            if from.is_empty() {
                return Ok(Err("Which files? Give their full paths.".into()));
            }
            for f in &from {
                let src = tryr!(guard(env, m, Some(&json!(f)), true, "that"));
                let to = js::join(&dest, &[&base_of(&src)]);
                if hands::is_inside(m, &js::ps(&src), &js::ps(&dest)) {
                    tryr!(rows.push(&action, &js::ps(&src), &js::ps(&to), "", "A folder can't go inside itself."));
                    continue;
                }
                let note = if src.is_dir() { "folder" } else { "" };
                let blocked = match secret_note(&src) {
                    "" => rows.target(&to),
                    s => s.to_string(),
                };
                tryr!(rows.push(&action, &js::ps(&src), &js::ps(&to), note, &blocked));
            }
            let n = from.len();
            Ok(Ok(Plan { label: format!("{} {n} item{} to {}", if action == "move" { "Move" } else { "Copy" }, plural(n), js::ps(&dest)), action, rows: rows.rows, ..Default::default() }))
        }
        "rename" => {
            let from = list_arg(args.get("paths"));
            if from.is_empty() {
                return Ok(Err("Which files? Give their full paths.".into()));
            }
            let single = match args.get("newName") {
                Some(Value::String(s)) if !js::trim(s).is_empty() => Some(js::trim(s).to_string()),
                _ => None,
            };
            if single.is_some() && from.len() > 1 {
                return Ok(Err("newName is for one file. For many files use find/replace, prefix, suffix or pattern.".into()));
            }
            let t = |k: &str| js::truthy(args.get(k));
            if single.is_none() && !t("find") && !t("prefix") && !t("suffix") && !t("pattern") {
                return Ok(Err("How should they be renamed? Give newName, find and replace, prefix, suffix, or a pattern like \"Holiday {n}\".".into()));
            }
            let mut n = if js::is_integer(args.get("start")) { js::number(args.get("start")) } else { 1.0 };
            let last = js::num_text(n + from.len() as f64 - 1.0);
            let pad_arg = js::number(args.get("pad"));
            let pad = 6f64.min(1f64.max(last.chars().count() as f64).max(if pad_arg.is_nan() { 0.0 } else { pad_arg })) as usize;
            for f in &from {
                let src = tryr!(guard(env, m, Some(&json!(f)), true, "that"));
                let dir = src.parent().map(Path::to_path_buf).unwrap_or_default();
                let (name, ext) = name_ext(&src);
                let keep_ext = if src.is_dir() { String::new() } else { ext };
                let mut base = single.clone().unwrap_or_else(|| name.clone());
                if single.is_none() {
                    if t("pattern") {
                        let num = js::num_text(n);
                        n += 1.0;
                        let num = if num.chars().count() < pad { format!("{}{num}", "0".repeat(pad - num.chars().count())) } else { num };
                        if name.contains('$') || num.contains('$') {
                            return unsupported("a rename pattern filled with a name holding $ (JavaScript's replace reads it as a pattern)");
                        }
                        base = js::string(args.get("pattern")).replace("{n}", &num).replace("{name}", &name);
                    }
                    if t("find") {
                        let rep = match args.get("replace") {
                            None | Some(Value::Null) => String::new(),
                            v => js::string(v),
                        };
                        base = base.split(js::string(args.get("find")).as_str()).collect::<Vec<_>>().join(&rep);
                    }
                    let part = |k: &str| if t(k) { js::string(args.get(k)) } else { String::new() };
                    base = format!("{}{base}{}", part("prefix"), part("suffix"));
                }
                let new_file = if single.is_some() && !extname(&base).is_empty() { base.clone() } else { format!("{base}{keep_ext}") };
                let to = dir.join(&new_file);
                let to_s = js::ps(&to);
                if bad_name(&new_file) || js::len16(&new_file) > 200 {
                    tryr!(rows.push("move", &js::ps(&src), &to_s, "", "That isn't a name Windows allows."));
                    continue;
                }
                if to == src {
                    tryr!(rows.push("move", &js::ps(&src), &to_s, "", "The name stays the same."));
                    continue;
                }
                let same_but_case = to_s.to_lowercase() == js::ps(&src).to_lowercase();
                let blocked = if same_but_case { String::new() } else { rows.target(&to) };
                tryr!(rows.push("move", &js::ps(&src), &to_s, "", &blocked));
            }
            let k = from.len();
            Ok(Ok(Plan { label: format!("Rename {k} item{}", plural(k)), action, rows: rows.rows, ..Default::default() }))
        }
        "tidy" => {
            let first = list_arg(args.get("paths")).into_iter().next().map(Value::String);
            let pick = [args.get("folder"), args.get("to")].into_iter().flatten().find(|v| js::truthy(Some(v))).cloned().or(first);
            let dir = tryr!(guard(env, m, pick.as_ref(), true, "That folder"));
            if !dir.is_dir() {
                return Ok(Err(format!("{} is not a folder.", js::ps(&dir))));
            }
            let recent = now - 2 * 60_000;
            let c = cx(env, m);
            // The rows go in the order fs.readdirSync lists the folder (js::read_dir).
            if let Ok(list) = js::read_dir(&dir) {
                for e in list {
                    if !e.file_type().is_ok_and(|t| t.is_file()) {
                        continue;
                    }
                    let name = e.file_name().to_string_lossy().into_owned();
                    let src = dir.join(&name);
                    if hands::is_sensitive(&c, &js::ps(&src)) || jsre::test(r"\.(crdownload|part|partial|download|tmp|opdownload)$", "i", &name) || jsre::test(r"^desktop\.ini$|^thumbs\.db$", "i", &name) {
                        continue;
                    }
                    let kind = kind_of(&name);
                    if kind.is_empty() {
                        continue;
                    }
                    let mtime = std::fs::metadata(&src).ok().and_then(|x| x.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
                    if mtime > recent {
                        continue;
                    }
                    let to = dir.join(kind).join(&name);
                    let kind_dir = dir.join(kind);
                    if !kind_dir.is_dir() && kind_dir.exists() {
                        tryr!(rows.push("move", &js::ps(&src), &js::ps(&to), "", &format!("There's a file called {kind} in the way.")));
                        continue;
                    }
                    let blocked = rows.target(&to);
                    tryr!(rows.push("move", &js::ps(&src), &js::ps(&to), kind, &blocked));
                }
            }
            let k = rows.rows.len();
            Ok(Ok(Plan { label: format!("Tidy {} into folders by kind ({k} file{})", js::ps(&dir), plural(k)), action, rows: rows.rows, ..Default::default() }))
        }
        "recycle" => {
            let from = list_arg(args.get("paths"));
            if from.is_empty() {
                return Ok(Err("Which files? Give their full paths.".into()));
            }
            let r = roots(env, m);
            for f in &from {
                let src = tryr!(guard(env, m, Some(&json!(f)), true, "that"));
                if r.iter().any(|x| js::resolve(Path::new(x)) == src) {
                    tryr!(rows.push("recycle", &js::ps(&src), "Recycle Bin", "", "That is one of your ticked folders itself; I only throw away things inside it."));
                    continue;
                }
                let note = if src.is_dir() { "folder".to_string() } else { mb(size_of(&src)) };
                tryr!(rows.push("recycle", &js::ps(&src), "Recycle Bin", &note, secret_note(&src)));
            }
            let k = from.len();
            Ok(Ok(Plan { label: format!("Put {k} item{} in the Recycle Bin", plural(k)), action, rows: rows.rows, ..Default::default() }))
        }
        "zip" => {
            let mut from = Vec::new();
            for f in list_arg(args.get("paths")) {
                from.push(tryr!(guard(env, m, Some(&json!(f)), true, "that")));
            }
            if from.is_empty() {
                return Ok(Err("Which files or folder? Give their full paths.".into()));
            }
            let first = from[0].clone();
            let base = first.parent().unwrap_or(Path::new("")).to_path_buf();
            let given = js::truthy(args.get("to"));
            let mut to = if given { tryr!(guard(env, m, args.get("to"), false, "that")) } else { base.join(format!("{}.zip", if from.len() == 1 { name_ext(&first).0 } else { base_of(&base) })) };
            if to.is_dir() {
                to = to.join(format!("{}.zip", name_ext(&first).0));
            }
            if extname(&js::ps(&to)).to_lowercase() != ".zip" {
                to = PathBuf::from(format!("{}.zip", js::ps(&to)));
            }
            if !given {
                to = tryr!(free_name(&to));
            }
            if from.iter().any(|f| f.parent() != Some(base.as_path())) {
                return Ok(Err("Zip things from one folder at a time.".into()));
            }
            let c = cx(env, m);
            let Ok(entries) = crate::zip::collect(&from, &base, &|p| hands::is_sensitive(&c, &js::ps(p))) else { return unsupported("zipping something the system can't read (Node's error names the system's code)") };
            let secrets: usize = from.iter().map(|f| if f.is_dir() { secrets_inside(env, m, f) } else { 0 }).sum();
            let bytes: u64 = entries.iter().map(|e| e.size).sum();
            let files = entries.iter().filter(|e| !e.dir).count();
            let note = format!("{files} files, {}{}", mb(bytes), if secrets > 0 { format!("; {secrets} file{} with keys or passwords left out", plural(secrets)) } else { String::new() });
            let from_s = if from.len() == 1 { js::ps(&first) } else { format!("{} items in {}", from.len(), js::ps(&base)) };
            let blocked = rows.target(&to);
            tryr!(rows.push("zip", &from_s, &js::ps(&to), &note, &blocked));
            if let Some(r) = rows.rows.last_mut() {
                r.sources = from.iter().map(|f| js::ps(f)).collect();
            }
            let label = format!("Zip {} into {}", if from.len() == 1 { base_of(&first) } else { format!("{} items", from.len()) }, base_of(&to));
            Ok(Ok(Plan { label, action, rows: rows.rows, ..Default::default() }))
        }
        "unzip" => {
            let pick = [args.get("path")].into_iter().flatten().find(|v| js::truthy(Some(v))).cloned().or_else(|| list_arg(args.get("paths")).into_iter().next().map(Value::String));
            let zip_file = tryr!(guard(env, m, pick.as_ref(), true, "That zip"));
            let stem = name_ext(&zip_file).0;
            let given = js::truthy(args.get("to"));
            let mut to = if given { tryr!(guard(env, m, args.get("to"), false, "that")) } else { tryr!(free_name(&zip_file.parent().unwrap_or(Path::new("")).join(&stem))) };
            if given && to.is_dir() {
                to = tryr!(free_name(&to.join(&stem)));
            }
            // Throws for unsafe or oversized zips.
            let (entries, total) = tryr!(crate::zip::read_list(&zip_file));
            let files = entries.iter().filter(|e| !e.dir).count();
            let blocked = rows.target(&to);
            tryr!(rows.push("unzip", &js::ps(&zip_file), &js::ps(&to), &format!("{files} files, {} unpacked, into a new folder", mb(total)), &blocked));
            Ok(Ok(Plan { label: format!("Unzip {} into {}", base_of(&zip_file), js::ps(&to)), action, rows: rows.rows, ..Default::default() }))
        }
        // Nov 30 gap fixes (tool-gaps.js). A new folder, one item per path.
        "make_folder" => {
            let mut dirs: Vec<String> = Vec::new();
            for d in list_arg(args.get("paths")).into_iter().chain(list_arg(args.get("to"))) {
                if !dirs.contains(&d) {
                    dirs.push(d);
                }
            }
            if dirs.is_empty() {
                return Ok(Err("Which folder? Give its full path.".into()));
            }
            for d in &dirs {
                let dir = tryr!(guard(env, m, Some(&json!(d)), false, "That folder"));
                let ps = js::ps(&dir);
                if bad_name(&base_of(&dir)) {
                    tryr!(rows.push("mkdir", &ps, &ps, "", "That isn't a name Windows allows."));
                    continue;
                }
                let blocked = if dir.exists() { if dir.is_dir() { "That folder is already there." } else { "A file with that name is already there." }.to_string() } else { rows.target(&dir) };
                tryr!(rows.push("mkdir", &ps, &ps, "new folder", &blocked));
            }
            let label = if dirs.len() == 1 { format!("Make the folder {}", js::ps(&js::resolve(Path::new(&dirs[0])))) } else { format!("Make {} folders", dirs.len()) };
            Ok(Ok(Plan { label, action, rows: rows.rows, ..Default::default() }))
        }
        // Read-only on or off, files only. Undo puts the old setting back.
        "read_only" | "writable" => {
            let from = list_arg(args.get("paths"));
            if from.is_empty() {
                return Ok(Err("Which files? Give their full paths.".into()));
            }
            let ro = action == "read_only";
            for f in &from {
                let src = tryr!(guard(env, m, Some(&json!(f)), true, "that"));
                tryr!(rows.push("mode", &js::ps(&src), if ro { "Read-only" } else { "Can be changed" }, "", if src.is_dir() { "Only files, not folders." } else { "" }));
                if let Some(r) = rows.rows.last_mut() {
                    r.ro = ro;
                }
            }
            let k = from.len();
            Ok(Ok(Plan { label: format!("Make {k} file{} {}", plural(k), if ro { "read-only" } else { "changeable again" }), action, rows: rows.rows, ..Default::default() }))
        }
        // delete for good: only when the user switched off the "Recycle Bin only" hard limit.
        "delete" => {
            if hands::limit_on(&env.cfg, "recycleOnly") {
                return Ok(Err("Deleting for good is off (\"Recycle Bin only\" is on in Settings, Hands). Use recycle instead: it goes to the Recycle Bin.".into()));
            }
            let from = list_arg(args.get("paths"));
            if from.is_empty() {
                return Ok(Err("Which files? Give their full paths.".into()));
            }
            let r = roots(env, m);
            for f in &from {
                let src = tryr!(guard(env, m, Some(&json!(f)), true, "that"));
                if r.iter().any(|x| js::resolve(Path::new(x)) == src) {
                    tryr!(rows.push("delete", &js::ps(&src), "Gone for good", "", "That is one of your ticked folders itself; I only delete things inside it."));
                    continue;
                }
                let note = format!("{}, can't be undone", if src.is_dir() { "folder".to_string() } else { mb(size_of(&src)) });
                tryr!(rows.push("delete", &js::ps(&src), "Gone for good", &note, secret_note(&src)));
            }
            let k = from.len();
            Ok(Ok(Plan { label: format!("Delete {k} item{} for good (no Recycle Bin, no undo)", plural(k)), action, rows: rows.rows, ..Default::default() }))
        }
        other => unsupported(format!("the Files Hand's {other} action")),
    }
}

/// recycle.js: whether the job goes to the inn's trash (Node on a computer without Bob's desktop window) and not the
/// Recycle Bin, which isn't ported.
fn inn_trash(env: &Env) -> Built<()> {
    let bin = match env.cfg.get("recycleBin") {
        Some(Value::Null) | None => env.os == super::Os::Win,
        Some(v) => js::truthy(Some(v)),
    };
    if bin {
        return unsupported("the Recycle Bin itself (recycle.js toRecycleBin and the desktop trash)");
    }
    Ok(())
}

/// recycle.js mayRecycle.
fn may_recycle(env: &Env, m: &crate::Machine, file: &Path, roots: &[String]) -> bool {
    let full = js::resolve(file);
    if jsre::test(r"^(settings\.json|config\.json|config\.example\.json|topics\.json|housekeeping\.json|about-me\.md|backstory\.md|refs\.json)$", "i", &base_of(&full)) {
        return false;
    }
    if roots.iter().any(|r| js::resolve(Path::new(r)) == full) {
        return false;
    }
    let trash = js::ps(&Path::new(&cfg_s(env, "dataDir")).join("trash"));
    if hands::is_inside(m, &trash, &js::ps(&full)) {
        return false;
    }
    roots.iter().any(|r| hands::is_inside(m, r, &js::ps(&full)))
}

/// recycle.js toTrash: into inn/bob/trash/<day>/, under a free name.
fn to_trash(env: &Env, file: &Path, day: &str) -> Built<PathBuf> {
    let dir = Path::new(&cfg_s(env, "dataDir")).join("trash").join(day);
    let _ = std::fs::create_dir_all(&dir);
    let (name, ext) = name_ext(file);
    let mut dest = dir.join(base_of(file));
    let mut n = 2;
    while dest.exists() {
        dest = dir.join(format!("{name} ({n}){ext}"));
        n += 1;
    }
    move_one(file, &dest)?;
    Ok(dest)
}

/// recycle.js recycle for one path: Some(where it went), or None when it may not go.
fn recycle(env: &Env, m: &crate::Machine, file: &Path, roots: &[String], day: &str) -> Built<Option<PathBuf>> {
    inn_trash(env)?;
    if !js::is_abs(&js::ps(file)) || !may_recycle(env, m, file, roots) || !file.exists() {
        return Ok(None);
    }
    to_trash(env, &js::resolve(file), day).map(Some)
}

/// fs.statSync(p).mode & 0o777. On Windows libuv reports 0o666, or 0o444 for a read-only file (unproven in our lab on
/// Windows, as we have yet to test).
fn mode_of(p: &Path) -> std::io::Result<u32> {
    let meta = std::fs::metadata(p)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Ok(meta.permissions().mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        Ok(if meta.permissions().readonly() { 0o444 } else { 0o666 })
    }
}

/// fs.chmodSync. On Windows only the owner's write bit counts: without it the file is read-only.
fn chmod(p: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let mut perm = std::fs::metadata(p)?.permissions();
        perm.set_readonly(mode & 0o200 == 0);
        std::fs::set_permissions(p, perm)
    }
}

fn sys<T>(r: std::io::Result<T>) -> Built<T> {
    r.or_else(|_| unsupported("a file job step the system refused (Node's error names the system's code)"))
}

/// moveOne: a rename (a move to another drive isn't ported).
fn move_one(from: &Path, to: &Path) -> Built<()> {
    if let Some(d) = to.parent() {
        sys(std::fs::create_dir_all(d))?;
    }
    sys(std::fs::rename(from, to))
}

/// fs.cpSync with recursive and preserveTimestamps.
fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = std::fs::metadata(from)?;
    if meta.is_dir() {
        std::fs::create_dir(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_all(&e.path(), &to.join(e.file_name()))?;
        }
    } else {
        if to.exists() {
            return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists));
        }
        std::fs::copy(from, to)?;
    }
    // preserveTimestamps: a file's time is kept; a folder's is left as the system sets it where it can't be opened.
    if let (Ok(f), Ok(t)) = (std::fs::File::options().write(!meta.is_dir()).read(meta.is_dir()).open(to), meta.modified()) {
        let _ = f.set_modified(t);
    }
    Ok(())
}

/// What a done job left: its journal entry (None when nothing was done), the rows done and the rows that failed.
pub struct Applied {
    pub job: Option<Value>,
    pub done: Vec<Row>,
    pub failed: Vec<(Row, String)>,
}

fn journal_file(env: &Env) -> PathBuf {
    Path::new(&cfg_s(env, "dataDir")).join("hands-journal.json")
}

fn load_journal(env: &Env) -> Vec<Value> {
    std::fs::read_to_string(journal_file(env)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// JSON.stringify(v, null, 1) written to a file.
pub(crate) fn write_json_one(file: &Path, v: &Value) -> std::io::Result<()> {
    std::fs::write(file, json_one(v))
}

/// JSON.stringify(v, null, 1).
pub(crate) fn json_one(v: &Value) -> String {
    // Two spaces a level from serde_json, one as Node's: a JSON text has no raw line breaks inside its strings.
    let two = serde_json::to_string_pretty(v).expect("json");
    let one: Vec<String> = two
        .split('\n')
        .map(|l| {
            let lead = l.len() - l.trim_start_matches(' ').len();
            format!("{}{}", " ".repeat(lead / 2), &l[lead..])
        })
        .collect();
    one.join("\n")
}

fn save_journal(env: &Env, list: &[Value]) -> Built<()> {
    let keep = &list[list.len().saturating_sub(50)..];
    let _ = std::fs::create_dir_all(cfg_s(env, "dataDir"));
    sys(write_json_one(&journal_file(env), &Value::Array(keep.to_vec())))
}

/// hands-files.js applyFiles: the ticked rows (every unblocked one when `picked` is None), each checked again first.
pub fn apply_files(env: &Env, m: &crate::Machine, plan: &Plan, picked: Option<&[String]>, id: &str, now: i64) -> Built<Applied> {
    let day = js::iso_time(now as f64)[..10].to_string();
    let mut steps: Vec<Value> = Vec::new();
    let mut made: Vec<PathBuf> = Vec::new();
    let (mut done, mut failed) = (Vec::new(), Vec::new());
    let mkdirs = |dir: &Path, steps: &mut Vec<Value>, made: &mut Vec<PathBuf>| -> Built<()> {
        let mut fresh = Vec::new();
        let mut d = dir.to_path_buf();
        while !d.exists() {
            fresh.insert(0, d.clone());
            match d.parent() {
                Some(p) => d = p.to_path_buf(),
                None => break,
            }
        }
        for x in fresh {
            sys(std::fs::create_dir(&x))?;
            if !made.contains(&x) {
                made.push(x.clone());
                steps.push(json!({ "op": "mkdir", "path": js::ps(&x) }));
            }
        }
        Ok(())
    };
    for r in &plan.rows {
        if !r.blocked.is_empty() || picked.is_some_and(|p| !p.contains(&r.id)) {
            continue;
        }
        let res: Built<Result<(), String>> = (|| {
            macro_rules! g {
                ($p:expr, $must:expr) => {
                    match guard(env, m, Some(&json!($p)), $must, "that") {
                        Ok(v) => v,
                        Err(e) => return Ok(Err(e)),
                    }
                };
            }
            match r.op.as_str() {
                "zip" => {
                    let _ = g!(r.to, false);
                    let to = PathBuf::from(&r.to);
                    if to.exists() {
                        return Ok(Err("Something with that name is there now.".into()));
                    }
                    let mut srcs = Vec::new();
                    for x in if r.sources.is_empty() { vec![r.from.clone()] } else { r.sources.clone() } {
                        srcs.push(g!(x, true));
                    }
                    if let Some(parent) = to.parent() {
                        mkdirs(parent, &mut steps, &mut made)?;
                    }
                    let c = cx(env, m);
                    let base = srcs[0].parent().unwrap_or(Path::new("")).to_path_buf();
                    let items = sys(crate::zip::collect(&srcs, &base, &|p| hands::is_sensitive(&c, &js::ps(p))))?;
                    if let Err(e) = sys(crate::zip::write_zip(&to, &items, m.local_offset))? {
                        return Ok(Err(e));
                    }
                    steps.push(json!({ "op": "create", "path": r.to }));
                }
                "unzip" => {
                    let _ = g!(r.from, true);
                    let _ = g!(r.to, false);
                    let to = PathBuf::from(&r.to);
                    if let Some(parent) = to.parent() {
                        mkdirs(parent, &mut steps, &mut made)?;
                    }
                    if let Err(e) = crate::zip::unzip(Path::new(&r.from), &to) {
                        return Ok(Err(e));
                    }
                    steps.push(json!({ "op": "create", "path": r.to }));
                }
                "mkdir" => {
                    let dir = g!(r.to, false);
                    if dir.exists() {
                        return Ok(Err("Something with that name is there now.".into()));
                    }
                    mkdirs(&dir, &mut steps, &mut made)?;
                }
                "mode" => {
                    let src = g!(r.from, true);
                    let was = sys(mode_of(&src))?;
                    // On Windows this is the file's read-only box.
                    sys(chmod(&src, if r.ro { was & !0o222 } else { was | 0o200 }))?;
                    steps.push(json!({ "op": "mode", "path": js::ps(&src), "was": was }));
                }
                "delete" => {
                    if hands::limit_on(&env.cfg, "recycleOnly") {
                        return Ok(Err("\"Recycle Bin only\" is on again, so nothing was deleted.".into()));
                    }
                    let src = g!(r.from, true);
                    if src.is_dir() && secrets_inside(env, m, &src) > 0 {
                        return Ok(Err("That folder now holds secret files.".into()));
                    }
                    sys(if src.is_dir() { std::fs::remove_dir_all(&src) } else { std::fs::remove_file(&src) })?;
                    steps.push(json!({ "op": "deleted", "from": js::ps(&src) }));
                }
                "recycle" => {
                    let src = g!(r.from, true);
                    if src.is_dir() && secrets_inside(env, m, &src) > 0 {
                        return Ok(Err("That folder now holds secret files.".into()));
                    }
                    let Some(went) = recycle(env, m, &src, &roots(env, m), &day)? else { return Ok(Err("Couldn't put it in the Recycle Bin.".into())) };
                    steps.push(json!({ "op": "recycle", "from": js::ps(&src), "trashedTo": js::ps(&went) }));
                }
                "move" | "copy" => {
                    let src = g!(r.from, true);
                    g!(r.to, false);
                    let to = PathBuf::from(&r.to);
                    let case_only = r.to.to_lowercase() == js::ps(&src).to_lowercase() && r.to != js::ps(&src);
                    if to.exists() && !case_only {
                        return Ok(Err("Something with that name is there now.".into()));
                    }
                    if src.is_dir() && secrets_inside(env, m, &src) > 0 {
                        return Ok(Err("That folder now holds secret files.".into()));
                    }
                    if let Some(parent) = to.parent() {
                        mkdirs(parent, &mut steps, &mut made)?;
                    }
                    if r.op == "copy" {
                        sys(copy_all(&src, &to))?;
                        steps.push(json!({ "op": "create", "path": r.to }));
                    } else {
                        if case_only {
                            return unsupported("a rename that only changes capitals (Node goes through a free name in between)");
                        }
                        move_one(&src, &to)?;
                        steps.push(json!({ "op": "move", "from": js::ps(&src), "to": r.to }));
                    }
                }
                other => return unsupported(format!("doing a Files Hand {other} row")),
            }
            Ok(Ok(()))
        })();
        match res? {
            Ok(()) => done.push(r.clone()),
            Err(why) => failed.push((r.clone(), why)),
        }
    }
    // Sort and rename (plan.prune): folders a move left empty are removed, up to (not including) the sorted folder.
    if !plan.prune.is_empty() && !done.is_empty() {
        let tops: Vec<String> = plan.prune.iter().map(|r| js::ps(&js::resolve(Path::new(r)))).collect();
        let mut dirs: Vec<String> = Vec::new();
        for r in &done {
            let d = js::ps(Path::new(&r.from).parent().unwrap_or(Path::new("")));
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
        // Longest first, as Array.prototype.sort leaves ties in their order.
        dirs.sort_by_key(|d| std::cmp::Reverse(js::len16(d)));
        let mut gone: Vec<String> = Vec::new();
        for d0 in dirs {
            let mut d = d0;
            while tops.iter().any(|t| hands::is_inside(m, t, &d) && *t != js::ps(&js::resolve(Path::new(&d)))) && !gone.contains(&d) {
                if !std::fs::read_dir(&d).is_ok_and(|mut l| l.next().is_none()) {
                    break;
                }
                if std::fs::remove_dir(&d).is_err() {
                    break;
                }
                gone.push(d.clone());
                steps.push(json!({ "op": "rmdir", "path": d }));
                d = js::ps(Path::new(&d).parent().unwrap_or(Path::new("")));
            }
        }
    }
    let job = if steps.is_empty() {
        None
    } else {
        let job = json!({ "id": id, "at": now, "label": plan.label, "steps": steps, "undone": false });
        let mut list = load_journal(env);
        list.push(job.clone());
        save_journal(env, &list)?;
        Some(job)
    };
    Ok(Applied { job, done, failed })
}

/// The answer file_hands gives once the job ran, the files-done event, and the new things Bob made (copies).
pub fn run_result(plan: &Plan, a: &Applied) -> (String, Value, Vec<String>) {
    let mut lines = vec![format!("{}: {} done.", plan.label, a.done.len())];
    if !a.failed.is_empty() {
        lines.push(format!("Not done: {}", a.failed.iter().map(|(r, why)| format!("{} ({why})", r.from)).collect::<Vec<_>>().join("; ")));
    }
    let skipped = plan.rows.len() - a.done.len() - a.failed.len();
    if skipped > 0 {
        lines.push(format!("{skipped} left as they were (blocked or not ticked)."));
    }
    if let Some(j) = &a.job {
        lines.push(format!("Undo id: {} (the user can also press Undo).", j["id"].as_str().unwrap_or("")));
    }
    let ev = json!({
        "type": "files-done",
        "job": a.job.as_ref().map(|j| json!({ "id": j["id"], "label": j["label"] })),
        "done": a.done.len(),
        "failed": a.failed.iter().map(|(r, why)| json!({ "from": r.from, "why": why })).collect::<Vec<_>>(),
    });
    let made = a.done.iter().filter(|r| ["copy", "zip", "unzip"].contains(&r.op.as_str()) && !r.to.is_empty()).map(|r| r.to.clone()).collect();
    (lines.join("\n"), ev, made)
}

/// hands.js offUndo: Undo belongs to Files and to Sort and rename; either one on is enough.
fn undo_off(env: &Env) -> Option<String> {
    let os = os_key(env);
    if hands::hand_on(&env.cfg, "files", os) || hands::hand_on(&env.cfg, "sort", os) {
        return None;
    }
    Some(hands::hand_off_why(&env.cfg, "files", os))
}

/// file_hands's Hand check (hands.js off).
pub fn files_off(env: &Env) -> Option<String> {
    let os = os_key(env);
    (!hands::hand_on(&env.cfg, "files", os)).then(|| hands::hand_off_why(&env.cfg, "files", os))
}

fn pick_job(list: &[Value], id: Option<&Value>) -> Option<usize> {
    match id.filter(|v| js::truthy(Some(v))) {
        Some(id) => list.iter().position(|x| x.get("id") == Some(id)),
        None => list.iter().rposition(|x| !js::truthy(x.get("undone"))),
    }
}

/// undoPreview: what undoJob would do, one line per step, newest first.
fn undo_preview(job: &Value) -> Built<Vec<(String, bool)>> {
    let mut rows = Vec::new();
    let s = |v: &Value, k: &str| js::string(v.get(k));
    for st in job["steps"].as_array().cloned().unwrap_or_default().iter().rev() {
        match st["op"].as_str().unwrap_or("") {
            "move" => {
                let (from, to) = (s(st, "from"), s(st, "to"));
                let case_only = to.to_lowercase() == from.to_lowercase();
                if !Path::new(&to).exists() {
                    rows.push((format!("{to} isn't there any more"), true));
                } else if Path::new(&from).exists() && !case_only {
                    rows.push((format!("Something is at {from} again, so {} stays", base_of(Path::new(&to))), true));
                } else {
                    rows.push((format!("Move back: {to} \u{2192} {from}"), false));
                }
            }
            "create" => {
                let p = s(st, "path");
                rows.push((if Path::new(&p).exists() { format!("To the Recycle Bin: {p}") } else { format!("Already gone: {p}") }, false));
            }
            "recycle" => {
                let (from, t) = (s(st, "from"), s(st, "trashedTo"));
                if !t.is_empty() && Path::new(&t).exists() && !Path::new(&from).exists() {
                    rows.push((format!("Put back: {from}"), false));
                } else {
                    rows.push((format!("{from}: restore it from the Recycle Bin yourself"), true));
                }
            }
            "mkdir" => rows.push((format!("Remove the new folder if it's still empty: {}", s(st, "path")), false)),
            "deleted" => rows.push((format!("{} was deleted for good", s(st, "from")), true)),
            "mode" => {
                let p = s(st, "path");
                rows.push(if Path::new(&p).exists() { (format!("Put the read-only setting back: {p}"), false) } else { (format!("{p} isn't there any more"), true) });
            }
            "rmdir" => {}
            other => return unsupported(format!("undoing a file job with a {other} step")),
        }
    }
    Ok(rows)
}

/// undo_files's check: the card, or the plain reason it can't be done.
pub fn undo_check(env: &Env, args: &Value) -> Built<Result<Value, String>> {
    if let Some(why) = undo_off(env) {
        return Ok(Err(why));
    }
    let list = load_journal(env);
    let Some(i) = pick_job(&list, args.get("id")) else { return Ok(Err("There is no file job to undo.".into())) };
    let j = &list[i];
    if js::truthy(j.get("undone")) {
        return Ok(Err("That job was already undone.".into()));
    }
    let rows = undo_preview(j)?;
    let cant = rows.iter().filter(|r| r.1).count();
    let n = j["steps"].as_array().map_or(0, Vec::len);
    let text = format!("Undo \"{}\" ({n} step{}): moved things go back, things I made go to the Recycle Bin.{}", js::string(j.get("label")), plural(n), if cant > 0 { format!(" {cant} can't be undone as things are now.") } else { String::new() });
    let mut diff = rows.iter().take(20).map(|(l, c)| format!("{} {l}", if *c { "\u{2717}" } else { "\u{2022}" })).collect::<Vec<_>>().join("\n");
    if rows.len() > 20 {
        diff.push_str(&format!("\n... {} more", rows.len() - 20));
    }
    Ok(Ok(json!({ "text": text, "diff": diff })))
}

/// undo_files's run (undoJob): last step first; moves go back, things Bob made go to the trash.
pub fn undo_run(env: &Env, m: &crate::Machine, args: &Value, now: i64) -> Built<Result<String, String>> {
    if let Some(why) = undo_off(env) {
        return Ok(Err(why));
    }
    let mut list = load_journal(env);
    let id = args.get("id").filter(|v| js::truthy(Some(v)));
    let Some(i) = pick_job(&list, id) else { return Ok(Err(if id.is_some() { "No file job with that id." } else { "There is nothing to undo." }.into())) };
    if js::truthy(list[i].get("undone")) {
        return Ok(Err("That job was already undone.".into()));
    }
    let day = js::iso_time(now as f64)[..10].to_string();
    let r = roots(env, m);
    let (mut failed, manual) = (Vec::<String>::new(), Vec::<String>::new());
    let s = |v: &Value, k: &str| js::string(v.get(k));
    for st in list[i]["steps"].as_array().cloned().unwrap_or_default().iter().rev() {
        match st["op"].as_str().unwrap_or("") {
            "move" => {
                let (from, to) = (s(st, "from"), s(st, "to"));
                if !Path::new(&to).exists() {
                    failed.push(format!("{to} isn't there any more."));
                    continue;
                }
                let case_only = to.to_lowercase() == from.to_lowercase();
                if Path::new(&from).exists() && !case_only {
                    failed.push(format!("Something is at {from} again."));
                    continue;
                }
                if case_only {
                    return unsupported("undoing a rename that only changed capitals");
                }
                move_one(Path::new(&to), Path::new(&from))?;
            }
            "create" => {
                let p = PathBuf::from(s(st, "path"));
                if !p.exists() {
                    continue;
                }
                let rr = if r.is_empty() { vec![js::ps(p.parent().unwrap_or(Path::new("")))] } else { r.clone() };
                if recycle(env, m, &p, &rr, &day)?.is_none() {
                    failed.push(format!("Couldn't put {} in the Recycle Bin.", js::ps(&p)));
                }
            }
            "rmdir" => sys(std::fs::create_dir_all(s(st, "path")))?,
            "deleted" => failed.push(format!("{} was deleted for good, so it can't come back.", s(st, "from"))),
            "mode" => {
                let p = PathBuf::from(s(st, "path"));
                if !p.exists() {
                    return unsupported("undoing a read-only change on a file that isn't there (Node's error names the system's code)");
                }
                sys(chmod(&p, st["was"].as_u64().unwrap_or(0o644) as u32))?;
            }
            "mkdir" => {
                let _ = std::fs::remove_dir(s(st, "path"));
            }
            "recycle" => {
                let (from, t) = (s(st, "from"), s(st, "trashedTo"));
                if !t.is_empty() && Path::new(&t).exists() && !Path::new(&from).exists() {
                    move_one(Path::new(&t), Path::new(&from))?;
                } else {
                    return unsupported("undoing a recycle whose file is in the Recycle Bin (Bob names it for the person)");
                }
            }
            other => return unsupported(format!("undoing a file job with a {other} step")),
        }
    }
    let label = js::string(list[i].get("label"));
    if let Some(o) = list[i].as_object_mut() {
        o.insert("undone".into(), json!(true));
        o.insert("undoneAt".into(), json!(now));
    }
    save_journal(env, &list)?;
    let mut out = vec![format!("Undid \"{label}\".")];
    if !failed.is_empty() {
        out.push(format!("Couldn't undo: {}", failed.join("; ")));
    }
    if !manual.is_empty() {
        out.push(format!("These are in the Windows Recycle Bin; restore them from there: {}", manual.join("; ")));
    }
    Ok(Ok(out.join("\n")))
}

/// The tools' one-line summaries.
pub fn summary(name: &str, args: &Value) -> String {
    if name == "undo_files" {
        let id = args.get("id").filter(|v| js::truthy(Some(v)));
        return format!("undo files{}", id.map(|v| format!(" {}", js::string(Some(v)))).unwrap_or_default());
    }
    let n = js::concat_list(args.get("paths").filter(|v| js::truthy(Some(v)))).len();
    let action = match args.get("action") {
        None => "undefined".to_string(),
        Some(Value::Null) => "null".into(),
        v => js::string(v),
    };
    format!("files: {action} {n} item(s)")
}

/// verify.js afterTool for file_hands: none done with a "Not done" line is a failure.
pub fn after(text: &str) -> bool {
    let done = jsre::first(r": (\d+) done\.", "", text).and_then(|m| m.get(1).cloned().flatten()).map(|(_, s)| s);
    let not_done = jsre::test(r"^Not done: (.+)$", "m", text);
    !(done.as_deref() == Some("0") && not_done)
}

/// The readable folders: readRoots, and the ticked Hands folders while Files or Sort is on (tools.js readableRoots).
pub fn readable_roots(env: &Env) -> Vec<PathBuf> {
    let os = os_key(env);
    let mut list: Vec<String> = env.cfg.get("readRoots").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    if hands::hand_on(&env.cfg, "files", os) || hands::hand_on(&env.cfg, "sort", os) {
        for f in hands::settings(&env.cfg)["folders"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            list.push(f.to_string());
        }
    }
    let mut seen = Vec::new();
    for x in list {
        if !seen.contains(&x) {
            seen.push(x);
        }
    }
    seen.into_iter().map(PathBuf::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_offered_is_the_nearest_one_there() {
        let home = std::env::temp_dir().join(format!("ls-offer-{}", std::process::id()));
        let docs = home.join("Docs");
        std::fs::create_dir_all(docs.join("inner")).unwrap();
        let (h, d) = (js::ps(&home), js::ps(&docs));
        let roots = vec![js::ps(&home.join("Downloads"))];
        let there = |p: &str| Path::new(p).is_dir();
        // A file that isn't there yet: its folder; past the first value that's inside a ticked folder.
        let args = json!({ "action": "move", "paths": [js::ps(&home.join("Downloads").join("a.txt")), js::ps(&docs.join("inner").join("new").join("b.txt"))] });
        assert_eq!(refused_folder(&args, &roots, &[], &there), js::ps(&docs.join("inner")));
        // A trailing / goes; a folder Bob may not have is never offered; nor is the top of the disk.
        assert_eq!(refused_folder(&json!({ "to": format!("{d}/") }), &roots, &[], &there), d);
        assert_eq!(refused_folder(&json!({ "to": d.clone() }), &roots, std::slice::from_ref(&h), &there), "");
        assert_eq!(refused_folder(&json!({ "to": "/" }), &roots, &[], &there), "");
        assert_eq!(refused_folder(&json!({ "to": "notes/a.txt" }), &roots, &[], &there), "");
        // Deeper than two levels is not looked at.
        assert_eq!(refused_folder(&json!({ "a": { "b": [d.clone()] } }), &roots, &[], &there), "");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn extname_as_node() {
        assert_eq!(extname("a.txt"), ".txt");
        assert_eq!(extname(".bashrc"), "");
        assert_eq!(extname("a."), ".");
        assert_eq!(extname("archive.tar.gz"), ".gz");
        assert_eq!(extname("noext"), "");
    }

    #[test]
    fn sizes_as_node() {
        assert_eq!(mb(10), "1 KB");
        assert_eq!(mb(1500), "2 KB");
        assert_eq!(mb(1_250_000), "1.3 MB");
        assert_eq!(mb(2_000_000_000), "2.0 GB");
    }

    #[test]
    fn windows_refused_names() {
        for n in ["con", "CON.txt", "a:b", " lead", "trail ", "..", "lpt1"] {
            assert!(bad_name(n), "{n}");
        }
        assert!(!bad_name("Holiday 01.jpg"));
    }

    #[test]
    fn verify_reads_the_done_count() {
        assert!(after("Move 1 item to /x: 1 done."));
        assert!(!after("Move 1 item to /x: 0 done.\nNot done: /a (gone)"));
        assert!(after("Move 2 items to /x: 1 done.\nNot done: /a (gone)"));
    }
}
