// Updates and removal: GET /api/update/check, POST /api/update/start, POST /api/update/restart, GET and POST
// /api/uninstall (update-routes.js, update.js, uninstall.js).
//
// Where Lightsmith differs from Bob, and why:
// - Bob checks github.com/MouseWurX/Bob and, on Windows, builds or swaps his own files in. Lightsmith checks its own
//   releases (github.com/MouseWurX/Lightsmith) and points to the installer there; it doesn't replace its own program
//   files yet, so `canRun` is false and Update says where to get the new version. Replacing the running program is a
//   change to people's computers that waits for the owner's go.
// - A release is named vX.Y.Z or preview-<commit>. A build knows its commit when the kit sets LIGHTSMITH_COMMIT at
//   build time; without it a preview can't be compared, and the check says so instead of guessing.
// - Remove Lightsmith runs the uninstaller the Windows installer (Inno Setup) left beside the program. Bob's own data
//   folder and downloaded models go only when ticked, after the app has closed, with Bob's rules for what may never
//   be removed (safe_to_remove).

use crate::js;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const RELEASES_PAGE: &str = "https://github.com/MouseWurX/Lightsmith/releases";
const LATEST: &str = "https://api.github.com/repos/MouseWurX/Lightsmith/releases?per_page=1";

/// This build's commit, when the kit named it.
pub fn build_commit() -> &'static str {
    option_env!("LIGHTSMITH_COMMIT").unwrap_or("")
}

/// "1.2.10" against "1.2.9": each part as a number, missing parts as 0.
fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| s.trim_start_matches('v').split(['.', '-']).map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        let o = a.get(i).unwrap_or(&0).cmp(b.get(i).unwrap_or(&0));
        if o != std::cmp::Ordering::Equal {
            return o;
        }
    }
    std::cmp::Ordering::Equal
}

/// Whether the release named `tag` is newer than this build: Some(true or false), or None when they can't be compared.
pub fn newer_than_this(tag: &str, version: &str, commit: &str) -> Option<bool> {
    if let Some(v) = tag.strip_prefix('v').filter(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit())) {
        return Some(compare_versions(v, version) == std::cmp::Ordering::Greater);
    }
    let sha = tag.strip_prefix("preview-")?;
    if commit.len() < 7 || sha.len() < 7 {
        return None;
    }
    Some(!(commit.starts_with(sha) || sha.starts_with(commit)))
}

/// The installer for this system among a release's files.
fn asset_for(assets: &[Value], platform: &str) -> Option<Value> {
    let want: &[&str] = match platform {
        "win32" => &["lightsmith-setup-windows", "lightsmith-kit-windows"],
        "darwin" => &["lightsmith-kit-mac"],
        _ => &["lightsmith-kit-linux"],
    };
    want.iter().find_map(|w| assets.iter().find(|a| a["name"].as_str().is_some_and(|n| n.starts_with(w))).cloned())
}

/// update.js checkAll: this build against the newest release on GitHub. A release that can't be read leaves
/// `githubError` saying why.
pub fn check(b: &Brain) -> Value {
    let version = crate::status::VERSION;
    let current = json!({ "release": version, "build": build_commit(), "label": version });
    let headers = [("User-Agent".to_string(), "Lightsmith".to_string()), ("Accept".to_string(), "application/vnd.github+json".to_string())];
    let (gh, error) = match b.outside.get(LATEST, &headers) {
        Ok(r) if r.status == 200 => match serde_json::from_str::<Value>(&r.body).ok().and_then(|v| v.get(0).cloned()) {
            Some(rel) => (Some(rel), String::new()),
            None => (None, "GitHub lists no release yet.".to_string()),
        },
        Ok(r) => (None, format!("GitHub answered {}.", r.status)),
        Err(e) => (None, format!("GitHub couldn't be reached ({e}).")),
    };
    let Some(rel) = gh else {
        return json!({ "current": current, "available": null, "newer": false, "source": null, "canRun": false, "from": "", "why": "", "github": null, "githubError": error, "page": RELEASES_PAGE });
    };
    let tag = rel["tag_name"].as_str().unwrap_or("").to_string();
    let page = rel["html_url"].as_str().filter(|u| u.starts_with("https://github.com/")).unwrap_or(RELEASES_PAGE).to_string();
    let asset = asset_for(rel["assets"].as_array().map(Vec::as_slice).unwrap_or(&[]), &b.machine.platform);
    let newer = newer_than_this(&tag, version, build_commit());
    let file = asset.as_ref().and_then(|a| a["name"].as_str()).unwrap_or("").to_string();
    let size_mb = asset.as_ref().and_then(|a| a["size"].as_f64()).map(|s| (s / 1e6).round()).unwrap_or(0.0);
    let get = if file.is_empty() { "the files for your system".to_string() } else { file.clone() };
    let why = match newer {
        Some(true) => format!("Download {get} from {page} and run it. Your chats, settings and models stay where they are."),
        Some(false) => String::new(),
        None => format!("This build doesn't say which release it is, so it can't tell whether {tag} is newer. The newest release is at {page}."),
    };
    let github = json!({ "label": tag, "page": page, "file": file, "sizeMB": js::num(size_mb), "newer": newer == Some(true), "why": why, "prerelease": rel["prerelease"] == true });
    json!({
        "current": current, "available": { "label": tag }, "newer": newer == Some(true), "source": null, "canRun": false,
        "from": if newer == Some(true) { "github" } else { "" }, "why": why, "github": github, "githubError": "", "page": page
    })
}

/// GET /api/update/check.
pub fn get_update_check(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(check(b))
}

/// POST /api/update/start: only on this computer. Lightsmith doesn't replace itself yet, so this says where the new
/// version is (409, as Node answers an update it can't run).
pub fn post_update_start(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, super::LOCAL_ONLY);
    }
    let r = check(b);
    if r["newer"] != true {
        let label = r.pointer("/current/label").and_then(Value::as_str).unwrap_or("");
        let why = r["githubError"].as_str().filter(|e| !e.is_empty()).map(|e| format!(" ({e})")).unwrap_or_default();
        return Reply::err(409, &format!("You already have the newest Lightsmith ({label}){why}."));
    }
    Reply::err(409, r["why"].as_str().unwrap_or("Lightsmith can't update itself here."))
}

/// POST /api/update/restart { when }: "Restart now" or "When it's done" for an update that is ready (update.js
/// requestRestart): the update window picks up update-restart.flag.
pub fn post_update_restart(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, super::LOCAL_ONLY);
    }
    let cfg = b.cfg();
    let st = crate::app::update_status(&cfg, &b.machine, js::now_ms());
    if st.get("ready").is_none_or(|r| !js::truthy(Some(r))) {
        return Reply::err(409, "There is no new version ready to switch to yet.");
    }
    let when = if c.body.as_ref().and_then(|v| v.get("when")).and_then(Value::as_str) == Some("done") { "done" } else { "now" };
    let data = PathBuf::from(js::string_or_empty(cfg.get("dataDir")));
    match std::fs::write(data.join("update-restart.flag"), when) {
        Ok(()) => Reply::ok(json!({ "ok": true, "when": when })),
        Err(e) => Reply::err(409, &e.to_string()),
    }
}

// ---------------------------------------------------------------- Remove Lightsmith

fn is_dir(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_dir())
}

fn low(p: &Path) -> String {
    js::ps(&js::resolve(p)).to_lowercase()
}

fn name_low(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// uninstall.js safeToRemove: never a folder that holds the home, the program, the user's own home folder, the system
/// folder or a drive's root.
/// The program folder itself is kept too, unless it is the folder being checked (the uninstaller takes it).
pub fn safe_to_remove(b: &Brain, dir: &Path, cfg: &Value, program: bool) -> bool {
    if dir.as_os_str().is_empty() {
        return false;
    }
    let r = low(dir);
    let sep = std::path::MAIN_SEPARATOR.to_string();
    let inside = |a: &str, k: &str| a == k || a.starts_with(&if k.ends_with(&sep) { k.to_string() } else { format!("{k}{sep}") });
    let root = js::resolve(dir).ancestors().last().map(Path::to_path_buf).unwrap_or_default();
    let system = b.machine.env.get("SystemRoot").cloned().unwrap_or_else(|| "C:\\Windows".into());
    let app = if program { String::new() } else { js::ps(&b.machine.app_dir) };
    let keep: Vec<String> = [js::string_or_empty(cfg.get("agentDir")), app, js::ps(&b.machine.home_dir), system, js::ps(&root)]
        .into_iter()
        .filter(|p| !p.is_empty())
        .map(|p| low(Path::new(&p)))
        .collect();
    !keep.iter().any(|k| r == *k || inside(k, &r))
}

/// Strictly inside: `a` under `b`, never `b` itself.
fn strictly_inside(a: &Path, b: &Path) -> bool {
    let (a, b) = (low(a), low(b));
    !b.is_empty() && a.starts_with(&format!("{b}{}", std::path::MAIN_SEPARATOR))
}

/// uninstall.js plan: what Remove Lightsmith would take, and whether it can run here.
pub fn plan(b: &Brain, cfg: &Value) -> Value {
    let s = |k: &str| PathBuf::from(js::string_or_empty(cfg.get(k)));
    let win = b.machine.platform == "win32";
    let unins = b.machine.app_dir.join("unins000.exe");
    let app = if win && unins.is_file() { js::ps(&b.machine.app_dir) } else { String::new() };
    let data = s("dataDir");
    let inn = if is_dir(&data) && name_low(&data) == "bob" && strictly_inside(&data, &s("innDir")) && safe_to_remove(b, &data, cfg, false) { js::ps(&data) } else { String::new() };
    let models = s("bobModelsDir");
    let models = if is_dir(&models) && name_low(&models) == "bob" && models.parent().is_some_and(|p| name_low(p) == "models") && safe_to_remove(b, &models, cfg, false) { js::ps(&models) } else { String::new() };
    let can_run = !app.is_empty();
    let why = if can_run {
        ""
    } else if !win {
        "Removing Lightsmith from here works on Windows. On a Mac, drag Lightsmith from Applications to the Bin; on Linux, delete the folder you unpacked it into."
    } else {
        "Lightsmith isn't running from an installed copy (there is no uninstaller beside it), so there is no program to remove. Delete the folder by hand."
    };
    json!({ "app": app, "inn": inn, "models": models, "canRun": can_run, "why": why })
}

/// GET /api/uninstall.
pub fn get_uninstall(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(plan(b, &b.cfg()))
}

/// POST /api/uninstall { confirm: "remove", notes, models }: only on this computer, after the window's confirm. The
/// uninstaller and the folders' removal wait for the app to close (a few seconds), then run on their own.
pub fn post_uninstall(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, super::LOCAL_ONLY);
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    if body.get("confirm").and_then(Value::as_str) != Some("remove") {
        return Reply::err(400, "Confirm first.");
    }
    let (notes, models) = (body.get("notes") == Some(&json!(true)), body.get("models") == Some(&json!(true)));
    let cfg = b.cfg();
    let p = plan(b, &cfg);
    if p["canRun"] != true {
        return Reply::err(409, p["why"].as_str().unwrap_or(""));
    }
    let app = PathBuf::from(p["app"].as_str().unwrap_or(""));
    if !safe_to_remove(b, &app, &cfg, true) {
        return Reply::err(409, &format!("Won't remove {}: it holds more than Lightsmith's program.", js::ps(&app)));
    }
    let inn = if notes { p["inn"].as_str().unwrap_or("").to_string() } else { String::new() };
    let mdl = if models { p["models"].as_str().unwrap_or("").to_string() } else { String::new() };
    // cmd waits for the app to close, removes the ticked folders, then starts Inno Setup's uninstaller.
    let q = |x: &str| format!("\"{}\"", x.replace('"', ""));
    let mut line = "timeout /t 5 /nobreak >nul".to_string();
    for d in [&inn, &mdl].into_iter().filter(|d| !d.is_empty()) {
        line.push_str(&format!(" & rmdir /s /q {}", q(d)));
    }
    line.push_str(&format!(" & start \"\" {}", q(&js::ps(&app.join("unins000.exe")))));
    let comspec = b.machine.env.get("ComSpec").filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| "cmd.exe".into());
    if !b.outside.launch(&comspec, &["/d".into(), "/s".into(), "/c".into(), line]) {
        return Reply::err(409, "The removal couldn't start.");
    }
    crate::logbook::log(&cfg, "settings", &format!("removing Lightsmith (notes {notes}, models {models})"));
    if let Some(d) = b.agent.get() {
        d.broadcast(json!({ "type": "announce", "text": "Closing. The uninstaller opens once Lightsmith has closed." }));
    }
    b.outside.window(&json!({ "do": "quit" }));
    Reply::ok(json!({ "ok": true, "removes": { "app": js::ps(&app), "inn": inn, "models": mdl } }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releases_compare_by_version_or_commit() {
        assert_eq!(newer_than_this("v0.2.0", "0.1.0", ""), Some(true));
        assert_eq!(newer_than_this("v0.1.0", "0.1.0", ""), Some(false));
        assert_eq!(newer_than_this("v0.1.10", "0.1.9", ""), Some(true));
        assert_eq!(newer_than_this("preview-853faea", "0.1.0", ""), None);
        assert_eq!(newer_than_this("preview-853faea", "0.1.0", "853faea1234"), Some(false));
        assert_eq!(newer_than_this("preview-483ec62", "0.1.0", "853faea1234"), Some(true));
        assert_eq!(newer_than_this("nightly", "0.1.0", "853faea1234"), None);
    }

    #[test]
    fn the_installer_for_each_system() {
        let a = vec![json!({ "name": "lightsmith-kit-windows-x64.zip" }), json!({ "name": "lightsmith-setup-windows-x64.exe" }), json!({ "name": "lightsmith-kit-mac-arm64.zip" })];
        assert_eq!(asset_for(&a, "win32").unwrap()["name"], "lightsmith-setup-windows-x64.exe");
        assert_eq!(asset_for(&a, "darwin").unwrap()["name"], "lightsmith-kit-mac-arm64.zip");
        assert!(asset_for(&a, "linux").is_none());
    }
}
