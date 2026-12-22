// The Files Hand: file_hands and undo_files (hands-files.js planFiles, planCard, applyFiles, undoJob, undoPreview,
// guardPath, shortPath; hands.js t.file_hands and t.undo_files).
//
// Every job is planned first: rows (one per file) that go on a card the user ticks before anything moves. Nothing is
// overwritten, nothing is hard-deleted unless the user switched "Recycle Bin only" off, and every job goes in the
// journal (hands-journal.json in the data folder) so undo_files can take it back. Only the folders ticked in Settings,
// Hands are touched, never read-only folders, the app's own folders, its settings or files with keys or passwords.
//
// print (the gap fix, tool-gaps.js printCommand) sends each ticked file to the default printer: Start-Process -Verb
// Print on Windows (the path in an environment key, never read as a command), lp on a Mac and Linux. Unproven in our
// lab, as we have yet to test, on a real printer.

use super::{unsupported, Built, Env};
use crate::hands::{self, Cx};
use crate::js;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const MAX_ROWS: usize = 500;
const ACTIONS: &[&str] = &["move", "copy", "rename", "tidy", "zip", "unzip", "recycle", "delete"];
/// The gap fixes' actions, each only while its switch (Settings, More tools) is on.
const GAP_ACTIONS: &[(&str, &str)] = &[("make_folder", "makeFolders"), ("read_only", "readOnlyFiles"), ("writable", "readOnlyFiles"), ("print", "printFiles")];

/// Where tidy sorts things. Anything else stays where it is.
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
const PARTIAL: &str = r"\.(crdownload|part|partial|download|tmp|opdownload)$";
const BAD_NAME: &str = r#"[<>:"/\\|?*\x00-\x1f]|^\s|\s$|^\.+$|^(con|prn|aux|nul|com\d|lpt\d)(\.|$)"#;

/// One row of a plan: one file and what happens to it.
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub id: String,
    pub op: String,
    pub from: String,
    pub to: String,
    pub note: String,
    pub blocked: String,
    /// zip: the things that go in it.
    pub sources: Vec<String>,
    /// read_only / writable: which way.
    pub ro: bool,
}

/// What a file job would do (planFiles): its action, its label and the rows.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub action: String,
    pub label: String,
    pub rows: Vec<Row>,
    /// Sort and rename (plan.prune): the folders whose emptied subfolders are removed after the moves.
    pub prune: Vec<String>,
}

/// The settings, the computer and the clock a Files job needs.
pub struct Fx<'a> {
    pub cx: Cx<'a>,
    pub env: &'a Env,
    pub now: i64,
    pub outside: Option<&'a dyn crate::outside::Outside>,
}

impl<'a> Fx<'a> {
    pub fn new(env: &'a Env, now: i64, outside: Option<&'a dyn crate::outside::Outside>) -> Built<Fx<'a>> {
        let Some(m) = env.machine.as_ref() else { return unsupported("the Files Hand without the computer's details") };
        Ok(Fx { cx: Cx { cfg: &env.cfg, m, config_file: env.home.config_file.clone() }, env, now, outside })
    }
    fn cfg(&self) -> &Value {
        &self.env.cfg
    }
    fn roots(&self) -> Vec<String> {
        hands::hands_roots(&self.cx)
    }
    pub(crate) fn env_cfg(&self) -> &Value {
        &self.env.cfg
    }
    pub(crate) fn sensitive(&self, p: &Path) -> bool {
        hands::is_sensitive(&self.cx, &js::ps(p))
    }
}

fn os_key(env: &Env) -> &'static str {
    match env.os {
        super::Os::Win => "win",
        super::Os::Mac => "mac",
        super::Os::Linux => "linux",
    }
}

/// hands.js off: Err(why) while the Files Hand is off.
fn off(env: &Env, id: &str) -> Result<(), String> {
    if hands::hand_on(&env.cfg, id, os_key(env)) {
        Ok(())
    } else {
        Err(hands::hand_off_why(&env.cfg, id, os_key(env)))
    }
}

/// hands.js off for the Hands that plan on the Files card (Sort and rename).
pub(crate) fn hand_off(env: &Env, id: &str) -> Result<(), String> {
    off(env, id)
}

/// guardPath for the Hands that plan on the Files card.
pub(crate) fn guard_path(fx: &Fx, p: Option<&Value>, must_exist: bool, what: &str) -> Result<PathBuf, String> {
    guard(fx, p, must_exist, what)
}

/// hands.js offUndo: undo works while Files or Sort and rename is on.
fn off_undo(env: &Env) -> Result<(), String> {
    if hands::hand_on(&env.cfg, "files", os_key(env)) || hands::hand_on(&env.cfg, "sort", os_key(env)) {
        Ok(())
    } else {
        off(env, "files")
    }
}

/// fileActions: the actions, and the gap fixes' while their switches are on.
pub fn file_actions(cfg: &Value) -> Vec<&'static str> {
    let mut out = ACTIONS.to_vec();
    out.extend(GAP_ACTIONS.iter().filter(|(_, k)| super::self_help::tool_on(cfg, k)).map(|(a, _)| *a));
    out
}

fn kind_of(name: &str) -> &'static str {
    let ext = crate::recycle::parse_name(Path::new(name)).1.to_lowercase();
    KINDS.iter().find(|(_, exts)| exts.contains(&ext.as_str())).map_or("", |(k, _)| k)
}

fn is_dir(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_dir())
}

/// tool-gaps.js printCommand: how to send one file to the default printer on this system (program, arguments,
/// environment). The path goes in an environment key on Windows, so no file name is ever read as a command.
pub(crate) fn print_command(file: &str, os: &str) -> Option<(&'static str, Vec<String>, std::collections::BTreeMap<String, String>)> {
    match os {
        "win" => Some(("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", "Start-Process -FilePath $env:BOB_PRINT_FILE -Verb Print"].map(String::from).to_vec(), [("BOB_PRINT_FILE".to_string(), file.to_string())].into())),
        "mac" | "linux" => Some(("lp", vec!["--".into(), file.into()], Default::default())),
        _ => None,
    }
}

fn size_of(p: &Path) -> u64 {
    std::fs::metadata(p).map_or(0, |m| m.len())
}

/// `[].concat(a || []).filter((x) => typeof x === 'string' && x.trim())`.
fn list_arg(v: Option<&Value>) -> Vec<String> {
    js::concat_list(v).into_iter().filter_map(|x| x.as_str().filter(|s| !s.trim().is_empty()).map(str::to_string)).collect()
}

/// The first truthy of these values (JavaScript's `a || b || c`).
fn first_truthy(vs: &[Option<&Value>]) -> Option<Value> {
    vs.iter().find(|v| js::truthy(**v)).and_then(|v| v.cloned())
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// hands-files.js mb: a size in GB, MB or KB.
fn mb(b: u64) -> String {
    let b = b as f64;
    if b >= 1e9 {
        format!("{} GB", crate::everyday::to_fixed(b / 1e9, 1))
    } else if b >= 1e6 {
        format!("{} MB", crate::everyday::to_fixed(b / 1e6, 1))
    } else {
        format!("{} KB", (b / 1e3).round().max(1.0))
    }
}

/// freeName: a free name next to `p` ("photo (2).jpg").
pub fn free_name(p: &Path) -> Result<PathBuf, String> {
    if !p.exists() {
        return Ok(p.to_path_buf());
    }
    let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
    let (name, ext) = crate::recycle::parse_name(p);
    (2..1000).map(|n| dir.join(format!("{name} ({n}){ext}"))).find(|c| !c.exists()).ok_or_else(|| "Too many files with that name already.".to_string())
}

/// `path.parse(p).name`.
fn stem(p: &Path) -> String {
    crate::recycle::parse_name(p).0
}

fn base_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn parent(p: &Path) -> PathBuf {
    p.parent().map(Path::to_path_buf).unwrap_or_else(|| p.to_path_buf())
}

fn has_drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\')
}

/// shortPath: ~ is the home folder; a short path to something that exists is looked for in the ticked folders and
/// used when exactly one of them has it.
fn short_path(fx: &Fx, s: &str, must_exist: bool) -> String {
    let s = s.trim();
    if s == "~" || s.starts_with("~/") || s.starts_with("~\\") {
        return js::ps(&fx.cx.m.home_dir.join(s[1..].trim_start_matches(['/', '\\'])));
    }
    if js::is_abs(s) || has_drive(s) || !must_exist {
        return s.to_string();
    }
    let hits: Vec<PathBuf> = fx.roots().iter().map(|r| Path::new(r).join(s)).filter(|f| f.exists()).collect();
    if hits.len() == 1 {
        js::ps(&hits[0])
    } else {
        s.to_string()
    }
}

/// guardPath: the full path, or a plain-English reason the Files Hand may not touch it.
fn guard(fx: &Fx, p: Option<&Value>, must_exist: bool, what: &str) -> Result<PathBuf, String> {
    let p = match p {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => return Err("A full path is needed.".into()),
    };
    let p = short_path(fx, &p, must_exist);
    if !js::is_abs(&p) && !has_drive(&p) {
        return Err(format!("Please give a full path, like C:\\Users\\you\\Downloads\\file.zip (got \"{p}\")."));
    }
    let full = js::resolve(Path::new(&p));
    let fs = js::ps(&full);
    if fx.sensitive(&full) {
        return Err("That holds keys or passwords, so it stays off-limits to me.".into());
    }
    let settings_file = fx.env.home.data_dir.join("settings.json");
    if js::resolve(&settings_file) == full {
        return Err("That's my own settings file, which I can't change.".into());
    }
    let mut ro = hands::read_only_roots(fx.cfg());
    ro.push(js::ps(&fx.cx.m.app_dir));
    ro.push(js::string_or_empty(fx.cfg().get("dataDir")));
    ro.retain(|r| !r.is_empty());
    if hands::inside_any(fx.cx.m, &ro, &fs) {
        return Err(format!("{fs} is read-only for me."));
    }
    let low = fs.to_lowercase();
    let trimmed = low.trim_end_matches(['/', '\\']).to_string();
    let own = [fx.cfg().get("agentDir"), fx.cfg().get("dataDir")];
    let holds_own = own.iter().filter(|d| js::truthy(**d)).map(|d| js::ps(&js::resolve(Path::new(&js::string(*d)))).to_lowercase()).any(|d| d == low || d.starts_with(&format!("{trimmed}{}", std::path::MAIN_SEPARATOR)));
    if holds_own {
        return Err(format!("{fs} is my own working folder (or holds it), so I don't move, rename or recycle it. To make a new folder, give its full path as the \"to\" of a move or copy."));
    }
    let roots = fx.roots();
    // Bob PR 489: the extra write folders (settings.json "extraWriteRoots") work with the Files Hand too, after every
    // refusal above.
    let extra: Vec<String> = super::run_tools::extra_write_roots(fx.env).iter().map(|p| js::ps(p)).collect();
    if !hands::inside_any(fx.cx.m, &roots, &fs) && !hands::inside_any(fx.cx.m, &extra, &fs) {
        return Err(if roots.is_empty() { "No folders are ticked for the Files Hand yet. Tick some in Settings, Hands.".to_string() } else { format!("I can only work with files in: {}. You can tick more folders in Settings, Hands.", roots.join("; ")) });
    }
    if must_exist && !full.exists() {
        return Err(format!("{} doesn't exist.", if what == "that" { fs } else { what.to_string() }));
    }
    Ok(full)
}

/// secretsInside: files with keys or passwords inside a folder (stops after 20000 entries or four found).
fn secrets_inside(fx: &Fx, dir: &Path) -> usize {
    fn walk(fx: &Fx, d: &Path, seen: &mut usize, found: &mut usize) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        let mut list: Vec<(String, bool)> = rd.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_dir()))).collect();
        list.sort();
        for (name, dir) in list {
            *seen += 1;
            if *seen > 20000 || *found > 3 {
                return;
            }
            let p = d.join(&name);
            if fx.sensitive(&p) {
                *found += 1;
            } else if dir {
                walk(fx, &p, seen, found);
            }
        }
    }
    let (mut seen, mut found) = (0, 0);
    walk(fx, dir, &mut seen, &mut found);
    found
}

fn secret_note(fx: &Fx, p: &Path) -> String {
    if is_dir(p) && secrets_inside(fx, p) > 0 {
        "This folder holds files with keys or passwords, so I leave it alone.".into()
    } else {
        String::new()
    }
}

struct Rows {
    rows: Vec<Row>,
    taken: HashSet<String>,
}

impl Rows {
    fn row(&mut self, mut r: Row) -> Result<(), String> {
        if self.rows.len() >= MAX_ROWS {
            return Err(format!("That is more than {MAX_ROWS} files in one go. Please split it up."));
        }
        r.id = (self.rows.len() + 1).to_string();
        self.rows.push(r);
        Ok(())
    }
    /// A target that's already there, or used by an earlier row.
    fn target(&mut self, to: &Path) -> String {
        if to.exists() {
            return "Something with that name is already there (nothing is overwritten).".into();
        }
        let k = js::ps(to).to_lowercase();
        if self.taken.contains(&k) {
            return "Two files would get the same name.".into();
        }
        self.taken.insert(k);
        String::new()
    }
}

fn row(op: &str, from: &Path, to: &Path) -> Row {
    Row { op: op.into(), from: js::ps(from), to: js::ps(to), ..Row::default() }
}

/// planFiles: what would happen, row by row. Nothing changes here.
pub fn plan(fx: &Fx, args: &Value) -> Built<Result<Plan, String>> {
    let action = js::string_or_empty(args.get("action"));
    let cfg = fx.cfg();
    if let Some((_, key)) = GAP_ACTIONS.iter().find(|(a, _)| *a == action) {
        if !super::self_help::tool_on(cfg, key) {
            return Ok(Err(format!("That's off: \"{action}\" needs its switch in Settings, How Bob works, More tools. Nothing was done; say so in one line. Never use another file action to fake it.")));
        }
    }
    let acts = file_actions(cfg);
    if !acts.contains(&action.as_str()) {
        return Ok(Err(format!("Unknown file action. Use one of: {}.", acts.join(", "))));
    }
    Ok(plan_action(fx, &action, args))
}

fn plan_action(fx: &Fx, action: &str, args: &Value) -> Result<Plan, String> {
    let mut rs = Rows { rows: Vec::new(), taken: HashSet::new() };
    let paths = list_arg(args.get("paths"));
    let need_paths = |p: &Vec<String>| if p.is_empty() { Err("Which files? Give their full paths.".to_string()) } else { Ok(()) };
    let done = |action: &str, label: String, rs: Rows| Ok(Plan { action: action.into(), label, rows: rs.rows, prune: Vec::new() });
    match action {
        "move" | "copy" => {
            let dest = guard(fx, args.get("to"), false, "The destination folder")?;
            if dest.exists() && !is_dir(&dest) {
                return Err(format!("{} is a file, not a folder.", js::ps(&dest)));
            }
            need_paths(&paths)?;
            for f in &paths {
                let src = guard(fx, Some(&json!(f)), true, "that")?;
                let to = dest.join(base_name(&src));
                if hands::is_inside(fx.cx.m, &js::ps(&src), &js::ps(&dest)) {
                    rs.row(Row { blocked: "A folder can't go inside itself.".into(), ..row(action, &src, &to) })?;
                    continue;
                }
                let note = if is_dir(&src) { "folder" } else { "" };
                let mut blocked = secret_note(fx, &src);
                if blocked.is_empty() {
                    blocked = rs.target(&to);
                }
                rs.row(Row { note: note.into(), blocked, ..row(action, &src, &to) })?;
            }
            let label = format!("{} {} item{} to {}", if action == "move" { "Move" } else { "Copy" }, paths.len(), plural(paths.len()), js::ps(&dest));
            done(action, label, rs)
        }
        "rename" => {
            need_paths(&paths)?;
            let single = args.get("newName").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
            if single.is_some() && paths.len() > 1 {
                return Err("newName is for one file. For many files use find/replace, prefix, suffix or pattern.".into());
            }
            let t = |k: &str| js::truthy(args.get(k));
            if single.is_none() && !t("find") && !t("prefix") && !t("suffix") && !t("pattern") {
                return Err("How should they be renamed? Give newName, find and replace, prefix, suffix, or a pattern like \"Holiday {n}\".".into());
            }
            let start = args.get("start").and_then(Value::as_f64).filter(|n| n.fract() == 0.0).map(|n| n as i64);
            let mut n = start.unwrap_or(1);
            let pad_arg = js::number(args.get("pad"));
            let pad_arg = if pad_arg.is_nan() { 0 } else { pad_arg as i64 };
            let pad = 6.min(1.max((n + paths.len() as i64 - 1).to_string().len() as i64).max(pad_arg)) as usize;
            for f in &paths {
                let src = guard(fx, Some(&json!(f)), true, "that")?;
                let (name, ext) = crate::recycle::parse_name(&src);
                let keep_ext = if is_dir(&src) { String::new() } else { ext };
                let mut base = single.clone().unwrap_or_else(|| name.clone());
                if single.is_none() {
                    if t("pattern") {
                        let num = format!("{:0>pad$}", n.to_string());
                        n += 1;
                        base = js::string(args.get("pattern")).replace("{n}", &num).replace("{name}", &name);
                    }
                    if t("find") {
                        let rep = match args.get("replace") {
                            None | Some(Value::Null) => String::new(),
                            v => js::string(v),
                        };
                        base = base.split(js::string(args.get("find")).as_str()).collect::<Vec<_>>().join(&rep);
                    }
                    base = format!("{}{base}{}", js::string_or_empty(args.get("prefix")), js::string_or_empty(args.get("suffix")));
                }
                let new_file = if single.is_some() && !crate::recycle::parse_name(Path::new(&base)).1.is_empty() { base } else { format!("{base}{keep_ext}") };
                let to = parent(&src).join(&new_file);
                if super::jsre::test(BAD_NAME, "i", &new_file) || js::len16(&new_file) > 200 {
                    rs.row(Row { blocked: "That isn't a name Windows allows.".into(), ..row("move", &src, &to) })?;
                    continue;
                }
                if to == src {
                    rs.row(Row { blocked: "The name stays the same.".into(), ..row("move", &src, &to) })?;
                    continue;
                }
                let same_but_case = js::ps(&to).to_lowercase() == js::ps(&src).to_lowercase();
                let blocked = if same_but_case { String::new() } else { rs.target(&to) };
                rs.row(Row { blocked, ..row("move", &src, &to) })?;
            }
            done(action, format!("Rename {} item{}", paths.len(), plural(paths.len())), rs)
        }
        "tidy" => {
            let first = paths.first().map(|p| json!(p));
            let pick = first_truthy(&[args.get("folder"), args.get("to"), first.as_ref()]);
            let dir = guard(fx, pick.as_ref(), true, "That folder")?;
            if !is_dir(&dir) {
                return Err(format!("{} is not a folder.", js::ps(&dir)));
            }
            let recent = (fx.now - 2 * 60_000) as f64;
            let mut names: Vec<(String, bool)> = std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().is_ok_and(|t| t.is_file()))).collect();
            names.sort();
            for (name, file) in names {
                if !file {
                    continue;
                }
                let src = dir.join(&name);
                if fx.sensitive(&src) || super::jsre::test(PARTIAL, "i", &name) || super::jsre::test(r"^desktop\.ini$|^thumbs\.db$", "i", &name) {
                    continue;
                }
                let kind = kind_of(&name);
                if kind.is_empty() {
                    continue;
                }
                let mtime = std::fs::metadata(&src).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_millis() as f64);
                if mtime > recent {
                    continue; // still downloading, or just arrived
                }
                let to = dir.join(kind).join(&name);
                let kd = dir.join(kind);
                if !is_dir(&kd) && kd.exists() {
                    rs.row(Row { blocked: format!("There's a file called {kind} in the way."), ..row("move", &src, &to) })?;
                    continue;
                }
                let blocked = rs.target(&to);
                rs.row(Row { note: kind.into(), blocked, ..row("move", &src, &to) })?;
            }
            let n = rs.rows.len();
            done(action, format!("Tidy {} into folders by kind ({n} file{})", js::ps(&dir), plural(n)), rs)
        }
        "zip" => {
            let mut from = Vec::new();
            for f in &paths {
                from.push(guard(fx, Some(&json!(f)), true, "that")?);
            }
            if from.is_empty() {
                return Err("Which files or folder? Give their full paths.".into());
            }
            let first = from[0].clone();
            let given = js::truthy(args.get("to"));
            let mut to = if given {
                guard(fx, args.get("to"), false, "that")?
            } else {
                let name = if from.len() == 1 { stem(&first) } else { base_name(&parent(&first)) };
                parent(&first).join(format!("{name}.zip"))
            };
            if is_dir(&to) {
                to = to.join(format!("{}.zip", stem(&first)));
            }
            if crate::recycle::parse_name(&to).1.to_lowercase() != ".zip" {
                to = PathBuf::from(format!("{}.zip", js::ps(&to)));
            }
            if !given {
                to = free_name(&to)?;
            }
            let base = parent(&first);
            if from.iter().any(|f| parent(f) != base) {
                return Err("Zip things from one folder at a time.".into());
            }
            let entries = crate::zip::collect(&from, &base, &|p| fx.sensitive(p));
            let secrets: usize = from.iter().map(|f| if is_dir(f) { secrets_inside(fx, f) } else { 0 }).sum();
            let bytes: u64 = entries.iter().map(|e| e.size).sum();
            let files = entries.iter().filter(|e| !e.dir).count();
            let left = if secrets > 0 { format!("; {secrets} file{} with keys or passwords left out", plural(secrets)) } else { String::new() };
            let shown_from = if from.len() == 1 { js::ps(&first) } else { format!("{} items in {}", from.len(), js::ps(&base)) };
            let blocked = rs.target(&to);
            rs.row(Row { op: "zip".into(), from: shown_from, to: js::ps(&to), sources: from.iter().map(|f| js::ps(f)).collect(), note: format!("{files} files, {}{left}", mb(bytes)), blocked, ..Row::default() })?;
            let what = if from.len() == 1 { base_name(&first) } else { format!("{} items", from.len()) };
            done(action, format!("Zip {what} into {}", base_name(&to)), rs)
        }
        "unzip" => {
            let first = paths.first().map(|p| json!(p));
            let pick = first_truthy(&[args.get("path"), first.as_ref()]);
            let zip = guard(fx, pick.as_ref(), true, "That zip")?;
            let given = js::truthy(args.get("to"));
            let mut to = if given { guard(fx, args.get("to"), false, "that")? } else { free_name(&parent(&zip).join(stem(&zip)))? };
            if given && is_dir(&to) {
                to = free_name(&to.join(stem(&zip)))?;
            }
            let (entries, total) = crate::zip::read_list(&zip)?;
            let files = entries.iter().filter(|e| !e.dir).count();
            let blocked = rs.target(&to);
            rs.row(Row { note: format!("{files} files, {} unpacked, into a new folder", mb(total)), blocked, ..row("unzip", &zip, &to) })?;
            done(action, format!("Unzip {} into {}", base_name(&zip), js::ps(&to)), rs)
        }
        "make_folder" => {
            let mut dirs: Vec<String> = Vec::new();
            for d in paths.iter().cloned().chain(list_arg(args.get("to"))) {
                if !dirs.contains(&d) {
                    dirs.push(d);
                }
            }
            if dirs.is_empty() {
                return Err("Which folder? Give its full path.".into());
            }
            for d in &dirs {
                let dir = guard(fx, Some(&json!(d)), false, "That folder")?;
                if super::jsre::test(BAD_NAME, "i", &base_name(&dir)) {
                    rs.row(Row { blocked: "That isn't a name Windows allows.".into(), ..row("mkdir", &dir, &dir) })?;
                    continue;
                }
                let blocked = if dir.exists() {
                    if is_dir(&dir) { "That folder is already there." } else { "A file with that name is already there." }.to_string()
                } else {
                    rs.target(&dir)
                };
                rs.row(Row { note: "new folder".into(), blocked, ..row("mkdir", &dir, &dir) })?;
            }
            let label = if dirs.len() == 1 { format!("Make the folder {}", js::ps(&js::resolve(Path::new(&dirs[0])))) } else { format!("Make {} folders", dirs.len()) };
            done(action, label, rs)
        }
        "print" => {
            need_paths(&paths)?;
            if print_command("x", os_key(fx.env)).is_none() {
                return Err("Printing isn't here on this system. Nothing was printed; say so.".into());
            }
            for f in &paths {
                let src = guard(fx, Some(&json!(f)), true, "that")?;
                let dir = is_dir(&src);
                rs.row(Row { op: "print".into(), from: js::ps(&src), to: "Default printer".into(), note: if dir { String::new() } else { mb(size_of(&src)) }, blocked: if dir { "Only files, not folders.".into() } else { String::new() }, ..Row::default() })?;
            }
            done(action, format!("Print {} file{} on the default printer (this can't be undone)", paths.len(), plural(paths.len())), rs)
        }
        "read_only" | "writable" => {
            need_paths(&paths)?;
            let ro = action == "read_only";
            for f in &paths {
                let src = guard(fx, Some(&json!(f)), true, "that")?;
                let blocked = if is_dir(&src) { "Only files, not folders." } else { "" };
                rs.row(Row { op: "mode".into(), from: js::ps(&src), to: if ro { "Read-only" } else { "Can be changed" }.into(), ro, blocked: blocked.into(), ..Row::default() })?;
            }
            let label = format!("Make {} file{} {}", paths.len(), plural(paths.len()), if ro { "read-only" } else { "changeable again" });
            done(action, label, rs)
        }
        "delete" => {
            if hands::limit_on(fx.cfg(), "recycleOnly") {
                return Err("Deleting for good is off (\"Recycle Bin only\" is on in Settings, Hands). Use recycle instead: it goes to the Recycle Bin.".into());
            }
            need_paths(&paths)?;
            let roots = fx.roots();
            for f in &paths {
                let src = guard(fx, Some(&json!(f)), true, "that")?;
                let mut r = Row { op: "delete".into(), from: js::ps(&src), to: "Gone for good".into(), ..Row::default() };
                if roots.iter().any(|x| js::resolve(Path::new(x)) == src) {
                    r.blocked = "That is one of your ticked folders itself; I only delete things inside it.".into();
                } else {
                    r.note = format!("{}, can't be undone", if is_dir(&src) { "folder".to_string() } else { mb(size_of(&src)) });
                    r.blocked = secret_note(fx, &src);
                }
                rs.row(r)?;
            }
            done(action, format!("Delete {} item{} for good (no Recycle Bin, no undo)", paths.len(), plural(paths.len())), rs)
        }
        _ => {
            need_paths(&paths)?;
            let roots = fx.roots();
            for f in &paths {
                let src = guard(fx, Some(&json!(f)), true, "that")?;
                let mut r = Row { op: "recycle".into(), from: js::ps(&src), to: "Recycle Bin".into(), ..Row::default() };
                if roots.iter().any(|x| js::resolve(Path::new(x)) == src) {
                    r.blocked = "That is one of your ticked folders itself; I only throw away things inside it.".into();
                } else {
                    r.note = if is_dir(&src) { "folder".to_string() } else { mb(size_of(&src)) };
                    r.blocked = secret_note(fx, &src);
                }
                rs.row(r)?;
            }
            done("recycle", format!("Put {} item{} in the Recycle Bin", paths.len(), plural(paths.len())), rs)
        }
    }
}

/// planCard: the card's words and its rows, after the text field the card starts with.
pub fn card(plan: &Plan) -> (String, Value) {
    let ok = plan.rows.iter().filter(|r| r.blocked.is_empty()).count();
    let count = if plan.rows.len() > 1 { format!(" ({ok} of {} can go)", plan.rows.len()) } else { String::new() };
    let tail = match plan.action.as_str() {
        "delete" => "This skips the Recycle Bin and can't be undone.",
        "print" => "Printing can't be undone.",
        _ => "Nothing is overwritten, and you can undo it.",
    };
    let rows: Vec<Value> = plan.rows.iter().map(|r| json!({ "id": r.id, "op": r.op, "from": r.from, "to": r.to, "note": r.note, "blocked": r.blocked })).collect();
    (format!("{}{count}. {tail}", plan.label), json!({ "plan": rows, "hand": true }))
}

/// file_hands' check: the plan (kept for the run) and its card, or why not (Node throws).
pub fn check(fx: &Fx, args: &Value) -> Built<Result<(Plan, String, Value), String>> {
    if let Err(e) = off(fx.env, "files") {
        return Ok(Err(e));
    }
    let p = match plan(fx, args)? {
        Ok(p) => p,
        Err(e) => return Ok(Err(e)),
    };
    if p.rows.is_empty() {
        return Ok(Err("There is nothing to do there (no files match).".into()));
    }
    let (text, extra) = card(&p);
    Ok(Ok((p, text, extra)))
}

// ---------------------------------------------------------------- doing it (applyFiles)

/// fs.cpSync with recursive, errorOnExist and preserveTimestamps: a copy that keeps the change times.
fn copy_keep_times(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{} already exists", to.display())));
    }
    let st = std::fs::metadata(from)?;
    if st.is_dir() {
        std::fs::create_dir_all(to)?;
        let mut kids: Vec<_> = std::fs::read_dir(from)?.flatten().map(|e| e.file_name()).collect();
        kids.sort();
        for k in kids {
            copy_keep_times(&from.join(&k), &to.join(&k))?;
        }
    } else {
        std::fs::copy(from, to)?;
    }
    if let Ok(t) = st.modified() {
        let _ = std::fs::File::options().write(st.is_file()).read(true).open(to).and_then(|f| f.set_modified(t));
    }
    Ok(())
}

fn to_err(e: std::io::Error) -> String {
    e.to_string()
}

/// What applyFiles did: the job (when anything changed), the rows done, and the rows that failed with why.
pub struct Applied {
    pub job: Option<Value>,
    pub done: Vec<Row>,
    pub failed: Vec<(Row, String)>,
}

/// applyFiles: the ticked rows of a plan (all rows not blocked when `picked` is None), each checked again first.
pub fn apply(fx: &Fx, plan: &Plan, picked: Option<&[String]>) -> Applied {
    let id = super::live::new_uuid()[..8].to_string();
    let mut steps: Vec<Value> = Vec::new();
    let mut made: HashSet<PathBuf> = HashSet::new();
    let (mut done, mut failed) = (Vec::new(), Vec::new());
    let mkdirs = |dir: &Path, steps: &mut Vec<Value>, made: &mut HashSet<PathBuf>| -> Result<(), String> {
        let mut fresh = Vec::new();
        let mut d = dir.to_path_buf();
        while !d.exists() {
            fresh.insert(0, d.clone());
            match d.parent() {
                Some(p) if p != d => d = p.to_path_buf(),
                _ => break,
            }
        }
        for x in fresh {
            std::fs::create_dir(&x).map_err(to_err)?;
            if made.insert(x.clone()) {
                steps.push(json!({ "op": "mkdir", "path": js::ps(&x) }));
            }
        }
        Ok(())
    };
    for r in &plan.rows {
        if !r.blocked.is_empty() || picked.is_some_and(|p| !p.contains(&r.id)) {
            continue;
        }
        let res = (|| -> Result<(), String> {
            let g = |p: &str, must: bool| guard(fx, Some(&json!(p)), must, "that");
            match r.op.as_str() {
                "mkdir" => {
                    let dir = g(&r.to, false)?;
                    if dir.exists() {
                        return Err("Something with that name is there now.".into());
                    }
                    mkdirs(&dir, &mut steps, &mut made)
                }
                "mode" => {
                    let src = g(&r.from, true)?;
                    let st = std::fs::metadata(&src).map_err(to_err)?;
                    let mut perm = st.permissions();
                    let was = mode_bits(&perm);
                    set_ro(&mut perm, r.ro);
                    std::fs::set_permissions(&src, perm).map_err(to_err)?;
                    steps.push(json!({ "op": "mode", "path": js::ps(&src), "was": was }));
                    Ok(())
                }
                "print" => {
                    let src = g(&r.from, true)?;
                    let (cmd, args, env) = print_command(&js::ps(&src), os_key(fx.env)).ok_or("Printing isn't here on this system.")?;
                    let real = crate::outside::Real;
                    let way: &dyn crate::outside::Outside = fx.outside.unwrap_or(&real);
                    let line = format!("{cmd} {}", args.join(" "));
                    match way.start(cmd, &args, &env, &[], std::time::Duration::from_secs(60)) {
                        Ok(ran) if ran.code == Some(0) => Ok(()),
                        Ok(ran) => Err(format!("Command failed: {line}{}", js::trim(&String::from_utf8_lossy(&ran.stderr)).lines().next().map(|l| format!("\n{l}")).unwrap_or_default())),
                        Err(e) => Err(e),
                    }
                }
                "zip" => {
                    let to = PathBuf::from(&r.to);
                    g(&r.to, false)?;
                    if to.exists() {
                        return Err("Something with that name is there now.".into());
                    }
                    let mut srcs = Vec::new();
                    for s in if r.sources.is_empty() { std::slice::from_ref(&r.from) } else { &r.sources[..] } {
                        srcs.push(g(s, true)?);
                    }
                    mkdirs(&parent(&to), &mut steps, &mut made)?;
                    let entries = crate::zip::collect(&srcs, &parent(&srcs[0]), &|p| fx.sensitive(p));
                    crate::zip::write_zip(&to, &entries, &fx.cx.m.local_offset)?;
                    steps.push(json!({ "op": "create", "path": r.to }));
                    Ok(())
                }
                "unzip" => {
                    g(&r.from, true)?;
                    g(&r.to, false)?;
                    mkdirs(&parent(Path::new(&r.to)), &mut steps, &mut made)?;
                    crate::zip::unzip(Path::new(&r.from), Path::new(&r.to))?;
                    steps.push(json!({ "op": "create", "path": r.to }));
                    Ok(())
                }
                "delete" => {
                    if hands::limit_on(fx.cfg(), "recycleOnly") {
                        return Err("\"Recycle Bin only\" is on again, so nothing was deleted.".into());
                    }
                    let src = g(&r.from, true)?;
                    if is_dir(&src) && secrets_inside(fx, &src) > 0 {
                        return Err("That folder now holds secret files.".into());
                    }
                    if is_dir(&src) { std::fs::remove_dir_all(&src) } else { std::fs::remove_file(&src) }.map_err(to_err)?;
                    steps.push(json!({ "op": "deleted", "from": js::ps(&src) }));
                    Ok(())
                }
                "recycle" => {
                    let src = g(&r.from, true)?;
                    if is_dir(&src) && secrets_inside(fx, &src) > 0 {
                        return Err("That folder now holds secret files.".into());
                    }
                    let roots: Vec<PathBuf> = fx.roots().iter().map(PathBuf::from).collect();
                    let res = crate::recycle::recycle_with(fx.cx.m, fx.outside, fx.cfg(), std::slice::from_ref(&src), Some(&roots), fx.now as f64);
                    if res.gone.is_empty() {
                        return Err("Couldn't put it in the Recycle Bin.".into());
                    }
                    let to = res.trashed.iter().find(|(f, _)| *f == src).map(|(_, d)| js::ps(d)).unwrap_or_default();
                    steps.push(json!({ "op": "recycle", "from": js::ps(&src), "trashedTo": to }));
                    Ok(())
                }
                _ => {
                    let src = g(&r.from, true)?;
                    g(&r.to, false)?;
                    let to = PathBuf::from(&r.to);
                    let case_only = r.to.to_lowercase() == js::ps(&src).to_lowercase() && r.to != js::ps(&src);
                    if to.exists() && !case_only {
                        return Err("Something with that name is there now.".into());
                    }
                    if is_dir(&src) && secrets_inside(fx, &src) > 0 {
                        return Err("That folder now holds secret files.".into());
                    }
                    mkdirs(&parent(&to), &mut steps, &mut made)?;
                    if r.op == "copy" {
                        copy_keep_times(&src, &to).map_err(to_err)?;
                        steps.push(json!({ "op": "create", "path": r.to }));
                    } else {
                        if case_only {
                            let mid = free_name(&PathBuf::from(format!("{}.renaming", js::ps(&src))))?;
                            std::fs::rename(&src, &mid).and_then(|_| std::fs::rename(&mid, &to)).map_err(to_err)?;
                        } else {
                            crate::recycle::move_any(&src, &to).map_err(to_err)?;
                        }
                        steps.push(json!({ "op": "move", "from": js::ps(&src), "to": r.to }));
                    }
                    Ok(())
                }
            }
        })();
        match res {
            Ok(()) => done.push(r.clone()),
            Err(why) => failed.push((r.clone(), why)),
        }
    }
    // Sort and rename (plan.prune): folders a move left empty are removed, up to (not including) the sorted folder.
    // Undo puts them back first. Folders holding anything at all (even hidden files) stay.
    if !plan.prune.is_empty() && !done.is_empty() {
        let tops: Vec<PathBuf> = plan.prune.iter().map(|r| js::resolve(Path::new(r))).collect();
        let mut dirs: Vec<PathBuf> = Vec::new();
        for r in &done {
            let d = parent(Path::new(&r.from));
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
        dirs.sort_by_key(|d| std::cmp::Reverse(js::ps(d).len()));
        let mut gone: HashSet<PathBuf> = HashSet::new();
        for d0 in dirs {
            let mut d = d0;
            while tops.iter().any(|t| hands::is_inside(fx.cx.m, &js::ps(t), &js::ps(&d)) && *t != js::resolve(&d)) && !gone.contains(&d) {
                if !std::fs::read_dir(&d).is_ok_and(|mut rd| rd.next().is_none()) {
                    break;
                }
                if std::fs::remove_dir(&d).is_err() {
                    break;
                }
                gone.insert(d.clone());
                steps.push(json!({ "op": "rmdir", "path": js::ps(&d) }));
                d = parent(&d);
            }
        }
    }
    let job = (!steps.is_empty()).then(|| json!({ "id": id, "at": fx.now, "label": plan.label, "steps": steps, "undone": false }));
    if let Some(j) = &job {
        let mut list = load_journal(fx.env);
        list.push(j.clone());
        save_journal(fx.env, &list);
    }
    Applied { job, done, failed }
}

#[cfg(unix)]
fn mode_bits(p: &std::fs::Permissions) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    p.mode() & 0o777
}
#[cfg(not(unix))]
fn mode_bits(p: &std::fs::Permissions) -> u32 {
    if p.readonly() {
        0o444
    } else {
        0o666
    }
}
#[cfg(unix)]
fn set_ro(p: &mut std::fs::Permissions, ro: bool) {
    use std::os::unix::fs::PermissionsExt;
    let was = p.mode() & 0o777;
    p.set_mode(if ro { was & !0o222 } else { was | 0o200 });
}
#[cfg(not(unix))]
fn set_ro(p: &mut std::fs::Permissions, ro: bool) {
    p.set_readonly(ro);
}
#[cfg(unix)]
fn mode_back(path: &Path, was: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(was))
}
#[cfg(not(unix))]
fn mode_back(path: &Path, was: u32) -> std::io::Result<()> {
    let mut p = std::fs::metadata(path)?.permissions();
    p.set_readonly(was & 0o222 == 0);
    std::fs::set_permissions(path, p)
}

/// file_hands' run: the job done as approved, and the lines the model reads. `made` gets the copies, zips and unzipped
/// folders (a card each in the chat).
pub fn run(fx: &Fx, plan: &Plan, picked: Option<&[String]>, emit: &dyn Fn(Value), made: &mut Vec<String>) -> Result<String, String> {
    off(fx.env, "files")?;
    let res = apply(fx, plan, picked);
    made.extend(res.done.iter().filter(|r| ["copy", "zip", "unzip"].contains(&r.op.as_str()) && !r.to.is_empty()).map(|r| r.to.clone()));
    let job = res.job.as_ref().map_or(Value::Null, |j| json!({ "id": j["id"], "label": j["label"] }));
    let failed: Vec<Value> = res.failed.iter().map(|(r, why)| json!({ "from": r.from, "why": why })).collect();
    emit(json!({ "type": "files-done", "job": job, "done": res.done.len(), "failed": failed }));
    let mut lines = vec![format!("{}: {} done.", plan.label, res.done.len())];
    if !res.failed.is_empty() {
        lines.push(format!("Not done: {}", res.failed.iter().map(|(r, why)| format!("{} ({why})", r.from)).collect::<Vec<_>>().join("; ")));
    }
    let skipped = plan.rows.len() - res.done.len() - res.failed.len();
    if skipped > 0 {
        lines.push(format!("{skipped} left as they were (blocked or not ticked)."));
    }
    if let Some(j) = &res.job {
        lines.push(format!("Undo id: {} (the user can also press Undo).", js::string(j.get("id"))));
    }
    Ok(lines.join("\n"))
}

// ---------------------------------------------------------------- the journal and Undo

fn journal_file(env: &Env) -> PathBuf {
    env.home.data_dir.join("hands-journal.json")
}

/// loadJournal: the file jobs, oldest first.
pub fn load_journal(env: &Env) -> Vec<Value> {
    std::fs::read_to_string(journal_file(env)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// saveJournal: the last 50 jobs, written straight (not a turn's change, as in Node).
fn save_journal(env: &Env, list: &[Value]) {
    let _ = std::fs::create_dir_all(&env.home.data_dir);
    let from = list.len().saturating_sub(50);
    let _ = std::fs::write(journal_file(env), super::file_tools::json_spaced(&Value::Array(list[from..].to_vec()), 1));
}

fn find_job(list: &[Value], id: &str) -> Option<usize> {
    if id.is_empty() {
        list.iter().rposition(|j| !js::truthy(j.get("undone")))
    } else {
        list.iter().position(|j| js::string_or_empty(j.get("id")) == id)
    }
}

fn steps_of(job: &Value) -> Vec<Value> {
    job.get("steps").and_then(Value::as_array).cloned().unwrap_or_default()
}

fn sv(s: &Value, k: &str) -> String {
    js::string_or_empty(s.get(k))
}

/// undoPreview: what undo would do, without doing it. Each row: (line, can't).
pub fn undo_preview(job: &Value) -> Vec<(String, bool)> {
    let mut rows = Vec::new();
    for s in steps_of(job).iter().rev() {
        let ex = |k: &str| Path::new(&sv(s, k)).exists();
        match s.get("op").and_then(Value::as_str).unwrap_or("") {
            "move" => {
                let (from, to) = (sv(s, "from"), sv(s, "to"));
                let case_only = to.to_lowercase() == from.to_lowercase();
                if !ex("to") {
                    rows.push((format!("{to} isn't there any more"), true));
                } else if ex("from") && !case_only {
                    rows.push((format!("Something is at {from} again, so {} stays", base_name(Path::new(&to))), true));
                } else {
                    rows.push((format!("Move back: {to} → {from}"), false));
                }
            }
            "create" => rows.push((if ex("path") { format!("To the Recycle Bin: {}", sv(s, "path")) } else { format!("Already gone: {}", sv(s, "path")) }, false)),
            "recycle" => {
                let t = sv(s, "trashedTo");
                if !t.is_empty() && ex("trashedTo") && !ex("from") {
                    rows.push((format!("Put back: {}", sv(s, "from")), false));
                } else {
                    rows.push((format!("{}: restore it from the Recycle Bin yourself", sv(s, "from")), true));
                }
            }
            "deleted" => rows.push((format!("{} was deleted for good", sv(s, "from")), true)),
            "mode" => rows.push(if ex("path") { (format!("Put the read-only setting back: {}", sv(s, "path")), false) } else { (format!("{} isn't there any more", sv(s, "path")), true) }),
            "mkdir" => rows.push((format!("Remove the new folder if it's still empty: {}", sv(s, "path")), false)),
            _ => {}
        }
    }
    rows
}

/// undo_files' check: the card's words and its list, or why not.
pub fn undo_check(env: &Env, args: &Value) -> Result<(String, String), String> {
    off_undo(env)?;
    let list = load_journal(env);
    let id = js::string_or_empty(args.get("id"));
    let Some(i) = find_job(&list, &id) else { return Err("There is no file job to undo.".into()) };
    let j = &list[i];
    if js::truthy(j.get("undone")) {
        return Err("That job was already undone.".into());
    }
    let rows = undo_preview(j);
    let cant = rows.iter().filter(|r| r.1).count();
    let n = steps_of(j).len();
    let text = format!(
        "Undo \"{}\" ({n} step{}): moved things go back, things I made go to the Recycle Bin.{}",
        sv(j, "label"),
        plural(n),
        if cant > 0 { format!(" {cant} can't be undone as things are now.") } else { String::new() }
    );
    let mut diff = rows.iter().take(20).map(|(l, c)| format!("{} {l}", if *c { "✗" } else { "•" })).collect::<Vec<_>>().join("\n");
    if rows.len() > 20 {
        diff.push_str(&format!("\n... {} more", rows.len() - 20));
    }
    Ok((text, diff))
}

/// What undoJob did: the job's label, the steps put back, those that failed, and those to restore by hand.
pub struct Undone {
    pub label: String,
    pub done: Vec<String>,
    pub failed: Vec<String>,
    pub manual: Vec<String>,
}

/// undoJob, and the lines the model reads: one job (the newest not yet undone when no id), last step first.
pub fn undo_run(fx: &Fx, args: &Value) -> Result<String, String> {
    off_undo(fx.env)?;
    let u = undo_job(fx, &js::string_or_empty(args.get("id")))?;
    let mut lines = vec![format!("Undid \"{}\".", u.label)];
    if !u.failed.is_empty() {
        lines.push(format!("Couldn't undo: {}", u.failed.join("; ")));
    }
    if !u.manual.is_empty() {
        lines.push(format!("These are in the Windows Recycle Bin; restore them from there: {}", u.manual.join("; ")));
    }
    Ok(lines.join("\n"))
}

/// hands-files.js undoJob: one job (the newest not yet undone when `id` is empty), last step first. The Hands page's
/// Undo calls it directly (the person's click is the approval, so no Hand needs to be on).
pub fn undo_job(fx: &Fx, id: &str) -> Result<Undone, String> {
    let mut list = load_journal(fx.env);
    let id = id.to_string();
    let Some(i) = find_job(&list, &id) else { return Err(if id.is_empty() { "There is nothing to undo." } else { "No file job with that id." }.into()) };
    if js::truthy(list[i].get("undone")) {
        return Err("That job was already undone.".into());
    }
    let (mut done, mut failed, mut manual): (Vec<String>, Vec<String>, Vec<String>) = (Vec::new(), Vec::new(), Vec::new());
    let roots: Vec<PathBuf> = fx.roots().iter().map(PathBuf::from).collect();
    for s in steps_of(&list[i]).iter().rev() {
        let res = (|| -> Result<(), String> {
            match s.get("op").and_then(Value::as_str).unwrap_or("") {
                "move" => {
                    let (from, to) = (PathBuf::from(sv(s, "from")), PathBuf::from(sv(s, "to")));
                    if !to.exists() {
                        return Err(format!("{} isn't there any more.", js::ps(&to)));
                    }
                    let case_only = js::ps(&to).to_lowercase() == js::ps(&from).to_lowercase();
                    if from.exists() && !case_only {
                        return Err(format!("Something is at {} again.", js::ps(&from)));
                    }
                    if case_only {
                        let mid = free_name(&PathBuf::from(format!("{}.renaming", js::ps(&to))))?;
                        std::fs::rename(&to, &mid).and_then(|_| std::fs::rename(&mid, &from)).map_err(to_err)?;
                    } else {
                        crate::recycle::move_any(&to, &from).map_err(to_err)?;
                    }
                    done.push(format!("Moved back: {}", sv(s, "from")));
                }
                "create" => {
                    let p = PathBuf::from(sv(s, "path"));
                    if !p.exists() {
                        done.push(format!("Already gone: {}", sv(s, "path")));
                        return Ok(());
                    }
                    let rr = if roots.is_empty() { vec![parent(&p)] } else { roots.clone() };
                    let r = crate::recycle::recycle_with(fx.cx.m, fx.outside, fx.cfg(), std::slice::from_ref(&p), Some(&rr), fx.now as f64);
                    if r.gone.is_empty() {
                        return Err(format!("Couldn't put {} in the Recycle Bin.", js::ps(&p)));
                    }
                    done.push(format!("To the Recycle Bin: {}", sv(s, "path")));
                }
                "rmdir" => {
                    let _ = std::fs::create_dir_all(sv(s, "path"));
                }
                "mkdir" => {
                    if std::fs::remove_dir(sv(s, "path")).is_ok() {
                        done.push(format!("Removed the empty folder {}", sv(s, "path")));
                    } // not empty any more: leave it
                }
                "recycle" => {
                    let (from, t) = (PathBuf::from(sv(s, "from")), sv(s, "trashedTo"));
                    if !t.is_empty() && Path::new(&t).exists() && !from.exists() {
                        crate::recycle::move_any(Path::new(&t), &from).map_err(to_err)?;
                        crate::recycle::forget_trash_info(Path::new(&t));
                        done.push(format!("Put back: {}", sv(s, "from")));
                    } else {
                        manual.push(js::ps(&from));
                    }
                }
                "deleted" => failed.push(format!("{} was deleted for good, so it can't come back.", sv(s, "from"))),
                "mode" => {
                    let was = s.get("was").and_then(Value::as_u64).unwrap_or(0o644) as u32;
                    mode_back(Path::new(&sv(s, "path")), was).map_err(to_err)?;
                    done.push(format!("Read-only setting put back: {}", sv(s, "path")));
                }
                _ => {}
            }
            Ok(())
        })();
        if let Err(e) = res {
            failed.push(e);
        }
    }
    let label = sv(&list[i], "label");
    if let Some(o) = list[i].as_object_mut() {
        o.insert("undone".into(), json!(true));
        o.insert("undoneAt".into(), json!(fx.now));
    }
    save_journal(fx.env, &list);
    Ok(Undone { label, done, failed, manual })
}

/// The Files part of the Hands line in the system prompt.
pub fn prompt_part(env: &Env) -> Built<String> {
    if !hands::hand_on(&env.cfg, "files", os_key(env)) {
        return Ok(String::new());
    }
    let Some(m) = env.machine.as_ref() else { return unsupported("the Files Hand's line without the computer's details") };
    let roots = hands::hands_roots(&Cx { cfg: &env.cfg, m, config_file: env.home.config_file.clone() });
    let shown = if roots.is_empty() { "(no folders ticked yet)".to_string() } else { roots.join("; ") };
    Ok(format!(" Files: only in {shown}. To undo a file job, call undo_files; it keeps the record, so don't answer from memory."))
}

// ---------------------------------------------------------------- the Add it card (folder-offer.js)

/// folder-offer.js FOLDER_REFUSED: an error that says the path is outside the ticked folders.
pub fn folder_refused(why: &str) -> bool {
    why.starts_with("I can only work with files in:") || why.starts_with("I can only save in:") || why.starts_with("No folders are ticked for the Files Hand")
}

fn fo_norm(p: &str) -> String {
    js::ps(&js::resolve(Path::new(p))).trim_end_matches(['/', '\\']).to_lowercase()
}

fn fo_inside(roots: &[String], p: &str) -> bool {
    let b = fo_norm(p);
    roots.iter().any(|r| {
        let a = fo_norm(r);
        b == a || b.starts_with(&format!("{a}{}", std::path::MAIN_SEPARATOR)) || b.starts_with(&format!("{a}\\")) || b.starts_with(&format!("{a}/"))
    })
}

/// folder-offer.js refusedFolder: the nearest folder that exists above (or at) the first full path in the call that
/// isn't inside a ticked folder. Never a drive or the top of the disk, never a folder in `never`.
pub fn refused_folder(args: &Value, roots: &[String], never: &[String]) -> String {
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
    let mut vals = Vec::new();
    walk(args, 0, &mut vals);
    let is_abs = |p: &str| has_drive(p) || p.starts_with('/') || p.starts_with("\\\\");
    for v in vals {
        if v.is_empty() || js::len16(&v) > 400 || !is_abs(&v) || fo_inside(roots, &v) {
            continue;
        }
        let mut f = v.trim_end_matches(['/', '\\']).to_string();
        for _ in 0..40 {
            if f.is_empty() || is_dir(Path::new(&f)) {
                break;
            }
            let up = js::ps(&parent(Path::new(&f)));
            if up == f {
                f.clear();
                break;
            }
            f = up;
        }
        let top = |p: &str| {
            let pb = Path::new(p);
            pb.parent().is_none() || (p.len() <= 3 && p.as_bytes().get(1) == Some(&b':'))
        };
        if f.is_empty() || top(f.trim_end_matches(['/', '\\'])) || f.trim_end_matches(['/', '\\']).is_empty() {
            continue;
        }
        if fo_inside(never, &f) {
            continue;
        }
        return f;
    }
    String::new()
}

/// The folders refusedFolder may offer, and those it never offers: the ticked ones, and read-only and Bob's own.
pub fn offer_roots(env: &Env) -> Option<(Vec<String>, Vec<String>)> {
    let m = env.machine.as_ref()?;
    let roots = hands::hands_roots(&Cx { cfg: &env.cfg, m, config_file: env.home.config_file.clone() });
    let mut never = hands::read_only_roots(&env.cfg);
    let data = js::string_or_empty(env.cfg.get("dataDir"));
    if !data.is_empty() {
        never.push(data);
    }
    Some((roots, never))
}

/// The ids of a card's ticked rows, as the approve call sends them.
pub fn picked_of(rows: &[Value]) -> Vec<String> {
    rows.iter().map(|r| js::string(Some(r))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_node_writes_them() {
        assert_eq!(mb(10), "1 KB");
        assert_eq!(mb(1_500), "2 KB");
        assert_eq!(mb(2_500_000), "2.5 MB");
        assert_eq!(mb(3_250_000_000), "3.3 GB");
    }

    #[test]
    fn tidy_sorts_by_kind() {
        assert_eq!(kind_of("a.JPG"), "Pictures");
        assert_eq!(kind_of("b.pdf"), "Documents");
        assert_eq!(kind_of("c.xyz"), "");
        assert!(super::super::jsre::test(BAD_NAME, "i", "con.txt"));
        assert!(super::super::jsre::test(BAD_NAME, "i", "a:b"));
        assert!(!super::super::jsre::test(BAD_NAME, "i", "Report 2026.pdf"));
        assert!(super::super::jsre::test(PARTIAL, "i", "x.CRDOWNLOAD"));
    }

    #[test]
    fn print_goes_to_the_default_printer_by_system() {
        let (cmd, args, env) = print_command("C:\\Docs\\a b.pdf", "win").unwrap();
        assert_eq!(cmd, "powershell.exe");
        assert!(args.last().unwrap().contains("$env:BOB_PRINT_FILE"), "the path never goes on the command line");
        assert_eq!(env.get("BOB_PRINT_FILE").map(String::as_str), Some("C:\\Docs\\a b.pdf"));
        let (cmd, args, env) = print_command("/home/sam/-x.pdf", "linux").unwrap();
        assert_eq!((cmd, args, env.len()), ("lp", vec!["--".to_string(), "/home/sam/-x.pdf".to_string()], 0));
        assert_eq!(print_command("/x", "mac").unwrap().0, "lp");
        assert!(print_command("/x", "android").is_none());
    }

    #[test]
    fn free_names_count_up() {
        let d = std::env::temp_dir().join(format!("ls-fh-free-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.zip"), "").unwrap();
        assert_eq!(free_name(&d.join("a.zip")).unwrap(), d.join("a (2).zip"));
        assert_eq!(free_name(&d.join("b.zip")).unwrap(), d.join("b.zip"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
