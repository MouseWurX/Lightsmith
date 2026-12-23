// Bob's way of throwing things away (recycle.js): never a hard delete. On Windows a file or folder goes to the Recycle
// Bin (the Microsoft.VisualBasic call, through PowerShell); anywhere else it moves into inn/bob/trash/<date>/, which
// plays the same part, or into the freedesktop.org Trash when the person sets recycleBin.
//
// Which one is chosen from the `Machine`'s platform, never the real computer's, so a test can't reach a real Recycle
// Bin: under a test (BOB_TEST=1 in the Machine's environment, as Node's IN_TEST) it is always Bob's own trash folder,
// unless the test names a pretend desktop Trash (desktopTrashDir) off Windows. PowerShell runs through `Outside`.
//
// Node behaviour kept:
// - Only paths inside the folders housekeeping may tidy are taken (tidyRoots: inn/bob, Bob's own pictures folder, the
//   reference shelf, the extra folders), never a whole root, never the trash itself, never settings and the like.
// - Node's Linux default is the desktop Trash only inside its Electron app (process.versions.electron). Lightsmith runs
//   no Electron, so on Linux the desktop Trash is used only when recycleBin is set, as for Bob run from source.
// - With recycleBin set on a Mac, Node writes a freedesktop.org Trash under ~/.local/share/Trash (not the Mac's own
//   ~/.Trash). Ported as Node does it.

use crate::chats::js::encode_uri_component;
use crate::js;
use crate::outside::Outside;
use crate::{Brain, Machine};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What `recycle` did: the paths that went, the ones refused, and (Bob's own trash, the desktop Trash) where each went.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Recycled {
    pub gone: Vec<PathBuf>,
    pub refused: Vec<PathBuf>,
    pub trashed: Vec<(PathBuf, PathBuf)>,
}

fn cfg_path(cfg: &Value, k: &str) -> Option<PathBuf> {
    cfg.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(PathBuf::from)
}

/// recycle.js tidyRoots: Bob's own data, his own pictures folder, the reference shelf, and the extra folders (absolute
/// strings only, as given).
pub fn tidy_roots(cfg: &Value) -> Vec<PathBuf> {
    let data = cfg_path(cfg, "dataDir").unwrap_or_default();
    let painter = cfg_path(cfg, "defaultPainterDir").or_else(|| cfg_path(cfg, "painterDir")).unwrap_or_default();
    let refs = cfg_path(cfg, "innDir").unwrap_or_default().join("references");
    let mut out = vec![data, painter, refs];
    for f in js::concat_list(cfg.pointer("/housekeeping/extraFolders")) {
        if let Some(s) = f.as_str().filter(|s| js::is_abs(s)) {
            out.push(PathBuf::from(s));
        }
    }
    out
}

/// recycle.js trashDir.
pub fn trash_dir(cfg: &Value) -> PathBuf {
    cfg_path(cfg, "dataDir").unwrap_or_default().join("trash")
}

/// config.js real: the real path where it exists; a path that isn't there keeps its parent's real path.
fn real(p: &Path) -> PathBuf {
    if let Ok(r) = std::fs::canonicalize(p) {
        // Windows' canonical form starts with \\?\, which Node's realpathSync.native doesn't give.
        let s = r.to_string_lossy();
        return s.strip_prefix(r"\\?\").map(PathBuf::from).unwrap_or(r);
    }
    match (p.parent(), p.file_name()) {
        (Some(parent), Some(name)) if parent != p && !parent.as_os_str().is_empty() => real(parent).join(name),
        _ => p.to_path_buf(),
    }
}

/// config.js norm: resolved, real, and lower case on Windows.
pub fn norm(m: &Machine, p: &Path) -> String {
    let r = js::ps(&real(&js::resolve(p)));
    if m.platform == "win32" {
        r.to_lowercase()
    } else {
        r
    }
}

/// config.js isInside: the same folder or under it.
pub fn is_inside(m: &Machine, root: &Path, target: &Path) -> bool {
    let (r, t) = (norm(m, root), norm(m, target));
    let sep = std::path::MAIN_SEPARATOR;
    t == r || t.starts_with(&if r.ends_with(sep) { r.clone() } else { format!("{r}{sep}") })
}

/// recycle.js NEVER: files never thrown away, wherever they are.
fn never(name: &str) -> bool {
    const NEVER: &[&str] = &["settings.json", "config.json", "config.example.json", "topics.json", "housekeeping.json", "about-me.md", "backstory.md", "refs.json"];
    let low = name.to_lowercase();
    NEVER.contains(&low.as_str())
}

/// recycle.js mayRecycle: an absolute path inside one of the roots, not a whole root, not in the trash.
pub fn may_recycle(m: &Machine, cfg: &Value, file: &Path, roots: &[PathBuf]) -> bool {
    if file.as_os_str().is_empty() || !js::is_abs(&js::ps(file)) {
        return false;
    }
    let full = js::resolve(file);
    if full.file_name().is_some_and(|n| never(&n.to_string_lossy())) {
        return false;
    }
    if roots.iter().any(|r| js::resolve(r) == full) {
        return false;
    }
    if is_inside(m, &trash_dir(cfg), &full) {
        return false;
    }
    roots.iter().any(|r| is_inside(m, r, &full))
}

/// path.parse: the name without its extension, and the extension (from the last dot, unless the name starts there).
pub fn parse_name(file: &Path) -> (String, String) {
    let base = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match base.rfind('.') {
        Some(i) if i > 0 => (base[..i].to_string(), base[i..].to_string()),
        _ => (base, String::new()),
    }
}

/// fs.renameSync, else fs.cpSync (recursive) and fs.rmSync: a move that also works across disks.
pub(crate) fn move_any(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    copy_all(from, to)?;
    if from.is_dir() {
        std::fs::remove_dir_all(from)
    } else {
        std::fs::remove_file(from)
    }
}

pub(crate) fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_all(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

/// The date part of an ISO time (UTC), as recycle.js stamp gives it.
fn day(now: f64) -> String {
    js::iso_time(now)[..10].to_string()
}

/// recycle.js toTrash: into inn/bob/trash/<day>/, as "name (2).ext" when the name is taken.
fn to_trash(cfg: &Value, file: &Path, now: f64) -> std::io::Result<PathBuf> {
    let dir = trash_dir(cfg).join(day(now));
    std::fs::create_dir_all(&dir)?;
    let base = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut dest = dir.join(&base);
    let (name, ext) = parse_name(file);
    let mut n = 2;
    while dest.exists() {
        dest = dir.join(format!("{name} ({n}){ext}"));
        n += 1;
    }
    move_any(file, &dest)?;
    Ok(dest)
}

/// The PowerShell line recycle.js toRecycleBin runs for many paths at once.
pub fn recycle_bin_script(files: &[PathBuf]) -> String {
    let list = files.iter().map(|f| format!("'{}'", js::ps(f).replace('\'', "''"))).collect::<Vec<_>>().join(",");
    format!("$ErrorActionPreference='Stop'; Add-Type -AssemblyName Microsoft.VisualBasic; foreach ($p in @({list})) {{ try {{ if (Test-Path -LiteralPath $p -PathType Container) {{ [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory($p, 'OnlyErrorDialogs', 'SendToRecycleBin') }} elseif (Test-Path -LiteralPath $p) {{ [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($p, 'OnlyErrorDialogs', 'SendToRecycleBin') }}; Write-Output ('OK ' + $p) }} catch {{ Write-Output ('NO ' + $p) }} }}")
}

/// recycle.js toRecycleBin: the paths PowerShell said went (two minutes at most, as Node's spawnSync timeout).
fn to_recycle_bin(outside: Option<&dyn Outside>, files: &[PathBuf]) -> Vec<PathBuf> {
    let Some(outside) = outside else { return Vec::new() };
    let args: Vec<String> = ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command"].iter().map(|s| s.to_string()).chain([recycle_bin_script(files)]).collect();
    let out = outside.run("powershell.exe", &args, Duration::from_secs(120)).unwrap_or_default();
    out.replace("\r\n", "\n").split('\n').filter_map(|l| l.strip_prefix("OK ")).map(PathBuf::from).collect()
}

/// recycle.js desktopTrashDir: desktopTrashDir in the config, else $XDG_DATA_HOME/Trash, else ~/.local/share/Trash.
pub fn desktop_trash_dir(m: &Machine, cfg: &Value) -> PathBuf {
    if let Some(d) = cfg_path(cfg, "desktopTrashDir") {
        return d;
    }
    m.env("XDG_DATA_HOME").filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| m.home_dir.join(".local").join("share")).join("Trash")
}

/// encodeURI, then ? and # encoded too (the .trashinfo Path= line).
pub fn trash_info_path(file: &str) -> String {
    let mut out = String::new();
    for ch in file.chars() {
        if ch.is_ascii_alphanumeric() || ";,/:@&=+$-_.!~*'()".contains(ch) {
            out.push(ch);
        } else {
            let mut buf = [0u8; 4];
            out.push_str(&encode_uri_component(ch.encode_utf8(&mut buf)));
        }
    }
    out
}

/// recycle.js toDesktopTrash: the item into files/, and a .trashinfo note into info/ (made first, exclusively).
/// `local_now` is the local time as milliseconds (the spec's DeletionDate has no zone).
fn to_desktop_trash(base: &Path, files: &[PathBuf], local_now: f64) -> Vec<(PathBuf, PathBuf)> {
    let into = base.join("files");
    let info = base.join("info");
    for d in [&into, &info] {
        let _ = std::fs::create_dir_all(d);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700));
        }
    }
    let when = js::iso_time(local_now)[..19].to_string();
    let mut went = Vec::new();
    for file in files {
        let (name, ext) = parse_name(file);
        let mut pick = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut n = 2;
        while into.join(&pick).exists() || info.join(format!("{pick}.trashinfo")).exists() {
            pick = format!("{name}.{n}{ext}");
            n += 1;
        }
        let note = info.join(format!("{pick}.trashinfo"));
        let text = format!("[Trash Info]\nPath={}\nDeletionDate={when}\n", trash_info_path(&js::ps(file)));
        let made = std::fs::OpenOptions::new().write(true).create_new(true).open(&note).and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()));
        #[cfg(unix)]
        if made.is_ok() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&note, std::fs::Permissions::from_mode(0o600));
        }
        let dest = into.join(&pick);
        if made.is_ok() && move_any(file, &dest).is_ok() {
            went.push((file.clone(), dest));
        } else {
            let _ = std::fs::remove_file(&note);
        }
    }
    went
}

/// recycle.js forgetTrashInfo: after Undo put an item back out of the desktop Trash, its note goes too.
pub fn forget_trash_info(dest: &Path) {
    let Some(dir) = dest.parent() else { return };
    if dir.file_name().is_none_or(|n| n != "files") {
        return;
    }
    let Some(base) = dir.parent() else { return };
    let note = base.join("info").join(format!("{}.trashinfo", dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    if note.exists() && !dest.exists() {
        let _ = std::fs::remove_file(note);
    }
}

/// Whether this Bob is under a test (recycle.js IN_TEST: BOB_TEST=1).
pub fn in_test(m: &Machine) -> bool {
    m.env("BOB_TEST") == Some("1")
}

/// recycle.js usesBin: recycleBin in the config wins; else Windows' Recycle Bin (Lightsmith runs no Electron, so
/// Linux keeps Bob's own trash unless recycleBin is set).
pub fn uses_bin(cfg: &Value, platform: &str) -> bool {
    match cfg.get("recycleBin") {
        Some(v) if !v.is_null() => js::truthy(Some(v)),
        _ => platform == "win32",
    }
}

/// The local time now in milliseconds (the desktop Trash's DeletionDate): UTC plus this computer's offset.
fn local_now(now: f64) -> f64 {
    #[cfg(unix)]
    {
        let secs = (now / 1000.0) as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: localtime_r only writes into the tm given to it.
        if !unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
            return now + tm.tm_gmtoff as f64 * 1000.0;
        }
    }
    now
}

/// recycle.js recycle: throws the given paths away and never fails for one bad path. `roots` defaults to the folders
/// housekeeping may tidy.
pub fn recycle(b: &Brain, cfg: &Value, paths: &[PathBuf], roots: Option<&[PathBuf]>) -> Recycled {
    recycle_at(b, cfg, paths, roots, js::now_ms())
}

pub fn recycle_at(b: &Brain, cfg: &Value, paths: &[PathBuf], roots: Option<&[PathBuf]>, now: f64) -> Recycled {
    recycle_with(&b.machine, Some(b.outside.as_ref()), cfg, paths, roots, now)
}

/// recycle_at for a caller with no Brain (the chat's Files Hand): the computer, and the way to run PowerShell when
/// there is one (with none, Windows' Recycle Bin refuses everything, as a failed PowerShell does).
pub fn recycle_with(m: &Machine, outside: Option<&dyn Outside>, cfg: &Value, paths: &[PathBuf], roots: Option<&[PathBuf]>, now: f64) -> Recycled {
    let own_roots;
    let roots = match roots {
        Some(r) => r,
        None => {
            own_roots = tidy_roots(cfg);
            &own_roots
        }
    };
    let mut r = Recycled::default();
    let mut ok = Vec::new();
    for p in paths {
        if !may_recycle(m, cfg, p, roots) {
            r.refused.push(p.clone());
            continue;
        }
        if !p.exists() {
            continue;
        }
        ok.push(js::resolve(p));
    }
    if ok.is_empty() {
        return r;
    }
    // 1.5.62: under a test it's Bob's own trash folder, unless the test names a pretend Trash folder (never on Windows).
    let win = m.platform == "win32";
    let use_bin = uses_bin(cfg, &m.platform) && !(in_test(m) && (win || cfg_path(cfg, "desktopTrashDir").is_none()));
    if use_bin && !win {
        let went = to_desktop_trash(&desktop_trash_dir(m, cfg), &ok, local_now(now));
        for p in ok {
            match went.iter().find(|(f, _)| *f == p) {
                Some((_, d)) => {
                    r.trashed.push((p.clone(), d.clone()));
                    r.gone.push(p);
                }
                None => r.refused.push(p),
            }
        }
    } else if use_bin {
        let went: Vec<PathBuf> = to_recycle_bin(outside, &ok).iter().map(|p| js::resolve(p)).collect();
        for p in ok {
            if went.contains(&p) && !p.exists() {
                r.gone.push(p);
            } else {
                r.refused.push(p);
            }
        }
    } else {
        for p in ok {
            match to_trash(cfg, &p, now) {
                Ok(d) => {
                    r.trashed.push((p.clone(), d));
                    r.gone.push(p);
                }
                Err(_) => r.refused.push(p),
            }
        }
    }
    r
}

/// The minute stamp in a "before" copy's name: an ISO time to the minute, ":" and "T" as "-".
pub fn minute_stamp(now: f64) -> String {
    js::iso_time(now)[..16].replace([':', 'T'], "-")
}

/// recycle.js backupToBin: a copy of a file made in inn/bob/tidy-backups and thrown away at once, so the "before"
/// version of something Bob is about to change ends up in the Recycle Bin. The copy's path, when it went.
pub fn backup_to_bin(b: &Brain, cfg: &Value, file: &Path, label: &str) -> Option<PathBuf> {
    if !file.exists() {
        return None;
    }
    let now = js::now_ms();
    let dir = cfg_path(cfg, "dataDir").unwrap_or_default().join("tidy-backups");
    let _ = std::fs::create_dir_all(&dir);
    let (name, ext) = parse_name(file);
    let copy = dir.join(format!("{name} ({label} {}){ext}", minute_stamp(now)));
    std::fs::copy(file, &copy).ok()?;
    let r = recycle_at(b, cfg, std::slice::from_ref(&copy), None, now);
    (!r.gone.is_empty()).then_some(copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;

    struct Ps(Mutex<Vec<Vec<String>>>);
    impl crate::outside::Outside for Ps {
        fn run(&self, file: &str, args: &[String], _: Duration) -> Option<String> {
            let mut all = vec![file.to_string()];
            all.extend(args.iter().cloned());
            self.0.lock().unwrap().push(all);
            None
        }
        fn get(&self, _: &str, _: &[(String, String)]) -> Result<crate::outside::WebReply, String> {
            Err("no web in tests".into())
        }
    }

    fn home(tag: &str) -> (PathBuf, Value) {
        let root = std::env::temp_dir().join(format!("ls-recycle-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("inn").join("bob");
        std::fs::create_dir_all(data.join("sub")).unwrap();
        let cfg = json!({ "dataDir": js::ps(&data), "innDir": js::ps(&root.join("inn")), "painterDir": js::ps(&root.join("inn").join("painter")) });
        (root, cfg)
    }

    fn brain(root: &Path, m: Machine) -> Brain {
        Brain::with_machine(crate::Home::new(root.join("config.json"), Some(root.to_path_buf()), &Value::Null), m)
    }

    #[test]
    fn own_trash_takes_files_inside_the_roots_and_refuses_the_rest() {
        let (root, cfg) = home("own");
        let data = root.join("inn").join("bob");
        std::fs::write(data.join("a.txt"), "1").unwrap();
        std::fs::write(data.join("sub").join("a.txt"), "2").unwrap();
        std::fs::write(data.join("settings.json"), "{}").unwrap();
        let b = brain(&root, Machine::test());
        let now = 1_764_700_000_000.0;
        let outside = root.join("elsewhere.txt");
        let r = recycle_at(&b, &cfg, &[data.join("a.txt"), data.join("sub").join("a.txt"), data.join("settings.json"), outside.clone(), data.clone(), data.join("missing")], None, now);
        let trash = data.join("trash").join("2025-12-02");
        assert_eq!(r.gone, vec![data.join("a.txt"), data.join("sub").join("a.txt")]);
        assert_eq!(r.refused, vec![data.join("settings.json"), outside, data.clone()]);
        assert_eq!(r.trashed[1].1, trash.join("a (2).txt"));
        assert_eq!(std::fs::read_to_string(trash.join("a (2).txt")).unwrap(), "2");
        // The trash itself is never thrown away again.
        assert_eq!(recycle_at(&b, &cfg, &[trash.join("a.txt")], None, now).refused.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn windows_asks_powershell_but_never_under_a_test() {
        let (root, cfg) = home("win");
        let data = root.join("inn").join("bob");
        std::fs::write(data.join("it's.txt"), "1").unwrap();
        let ps = std::sync::Arc::new(Ps(Mutex::new(vec![])));
        let mut m = Machine::test();
        m.platform = "win32".into();
        let mut b = brain(&root, m);
        b.outside = ps.clone();
        // Machine::test() is under a test (BOB_TEST=1): Bob's own trash.
        let r = recycle_at(&b, &cfg, &[data.join("it's.txt")], None, 0.0);
        assert_eq!(r.gone.len(), 1);
        assert!(ps.0.lock().unwrap().is_empty());
        // Outside a test, PowerShell is asked; nothing said OK, so the file is refused and stays.
        std::fs::write(data.join("it's.txt"), "1").unwrap();
        b.machine.env.remove("BOB_TEST");
        let r = recycle_at(&b, &cfg, &[data.join("it's.txt")], None, 0.0);
        assert_eq!(r.refused.len(), 1);
        let calls = ps.0.lock().unwrap();
        assert_eq!(calls[0][0], "powershell.exe");
        assert!(calls[0][6].contains("it''s.txt'"), "{}", calls[0][6]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pretend_desktop_trash_gets_the_item_and_its_note() {
        let (root, mut cfg) = home("desk");
        let data = root.join("inn").join("bob");
        std::fs::write(data.join("a b#.txt"), "1").unwrap();
        cfg["recycleBin"] = json!(true);
        cfg["desktopTrashDir"] = json!(js::ps(&root.join("Trash")));
        let b = brain(&root, Machine::test());
        let base = root.join("Trash");
        std::fs::create_dir_all(base.join("files")).unwrap();
        std::fs::write(base.join("files").join("a b#.txt"), "taken").unwrap();
        let went = to_desktop_trash(&base, &[data.join("a b#.txt")], 1_764_700_000_000.0);
        assert_eq!(went[0].1, base.join("files").join("a b#.2.txt"));
        let note = std::fs::read_to_string(base.join("info").join("a b#.2.txt.trashinfo")).unwrap();
        let path_line = format!("[Trash Info]\nPath={}\n", trash_info_path(&js::ps(&data.join("a b#.txt"))));
        assert!(note.starts_with(&path_line) && note.contains("a%20b%23.txt\n") && note.ends_with("DeletionDate=2025-12-02T18:26:40\n"), "{note}");
        // recycle() itself picks the pretend Trash under a test, since one is named.
        std::fs::write(data.join("c.txt"), "1").unwrap();
        let r = recycle(&b, &cfg, &[data.join("c.txt")], None);
        assert_eq!(r.trashed[0].1, base.join("files").join("c.txt"));
        std::fs::remove_file(base.join("files").join("c.txt")).unwrap();
        forget_trash_info(&base.join("files").join("c.txt"));
        assert!(!base.join("info").join("c.txt.trashinfo").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn names_part_as_path_parse_does() {
        assert_eq!(parse_name(Path::new("a.tar.gz")), ("a.tar".into(), ".gz".into()));
        assert_eq!(parse_name(Path::new(".hidden")), (".hidden".into(), "".into()));
        assert_eq!(parse_name(Path::new("x.")), ("x".into(), ".".into()));
        assert_eq!(minute_stamp(1_764_700_000_123.0), "2025-12-02-18-26");
        assert!(uses_bin(&json!({}), "win32") && !uses_bin(&json!({}), "linux") && uses_bin(&json!({ "recycleBin": 1 }), "linux") && !uses_bin(&json!({ "recycleBin": false }), "win32"));
    }
}
