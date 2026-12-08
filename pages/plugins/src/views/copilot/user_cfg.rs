//! Turning the game's telemetry on and off in its user.cfg (Windows only, like the game).
//!
//! The changes are pure text functions, so they are tested without touching any file:
//! - [`add`] puts our block of telemetry lines at the top of the file and turns off (comments out, with our marker)
//!   any existing line for the same settings, so the file says one thing. Game actions stay off
//!   (`server.game.telemetry.trigger.actions.enabled = 0`) unless Voice commands is on ([`add_with`]). The option that opens telemetry to the network is never
//!   added or changed.
//! - [`undo`] takes out exactly what `add` did: the block goes, the commented lines come back as they were.
//!
//! `undo(add(x)) == x` for any file without our markers, line ends (CRLF or LF) included, and `add` run twice gives
//! the same text as once.
//!
//! The game doesn't document these settings. The names are the ones the sc-telemetry project found in the game and
//! saw work on a PTU build on 2026-11-20 (https://github.com/greenygh0st/sc-telemetry); unproven in our lab, as we have
//! yet to test. They are startup settings: the game reads them only when it starts.
use std::path::{Path, PathBuf};

/// The settings we write, in order. Telemetry on, game actions off.
pub const LINES: &[(&str, &str)] = &[("server.game.telemetry.enabled", "1"), ("server.game.telemetry.trigger.actions.enabled", "0")];

const BEGIN: &str = "; Lightsmith telemetry: begin (Lightsmith's Undo removes this block)";
const END: &str = "; Lightsmith telemetry: end";
/// Put in front of a line of yours that `add` turned off, so `undo` can bring it back.
const OFF: &str = "; Lightsmith turned off: ";

/// The setting a line sets, lowercase ("server.game.telemetry.enabled"), or None for comments and blank lines.
fn key_of(line: &str) -> Option<String> {
    let l = line.trim();
    if l.is_empty() || l.starts_with(';') || l.starts_with("--") || l.starts_with('#') || l.starts_with("//") {
        return None;
    }
    let end = l.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(l.len());
    Some(l[..end].to_ascii_lowercase())
}

fn ours(key: &str) -> bool { LINES.iter().any(|(k, _)| k.eq_ignore_ascii_case(key)) }

/// Whether the text already has our block.
pub fn is_on(text: &str) -> bool { text.lines().any(|l| l.trim_end_matches('\r') == BEGIN) }

/// The file with telemetry turned on and game actions off. Everything else is kept as it was.
pub fn add(text: &str) -> String { add_with(text, false) }

/// The file with telemetry turned on, and game actions on or off.
pub fn add_with(text: &str, actions: bool) -> String {
    let base = undo(text);
    let nl = if base.contains("\r\n") || (base.is_empty() && cfg!(windows)) { "\r\n" } else { "\n" };
    let mut out = String::with_capacity(base.len() + 256);
    out.push_str(BEGIN);
    out.push_str(nl);
    for (k, v) in LINES {
        let v = if k.contains("trigger.actions") && actions { "1" } else { v };
        out.push_str(&format!("{k} = {v}{nl}"));
    }
    out.push_str(END);
    out.push_str(nl);
    for line in base.split_inclusive('\n') {
        if key_of(line).is_some_and(|k| ours(&k)) {
            out.push_str(OFF);
        }
        out.push_str(line);
    }
    out
}

/// The file with what `add` did taken out. Text without our block or markers comes back unchanged.
pub fn undo(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_block = false;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\r', '\n']);
        if bare == BEGIN {
            in_block = true;
            continue;
        }
        if in_block {
            if bare == END {
                in_block = false;
            }
            continue;
        }
        out.push_str(line.strip_prefix(OFF).unwrap_or(line));
    }
    out
}

/// Where the backup of `cfg` goes, next to it.
pub fn backup_path(cfg: &Path) -> PathBuf {
    let mut name = cfg.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".lightsmith-backup");
    cfg.with_file_name(name)
}

/// The user.cfg of every channel installed under the game folder (LIVE, PTU, ...): each channel reads its own.
pub fn channel_files(game_dir: &Path) -> Vec<PathBuf> {
    super::live::discover::CHANNELS.iter().map(|c| game_dir.join(c)).filter(|d| d.is_dir()).map(|d| d.join("user.cfg")).collect()
}

/// Turns telemetry on in the user.cfg at `cfg` (a missing file is created). Before the first change the file is
/// copied to `user.cfg.lightsmith-backup`; an existing backup is kept, so it always holds your file from before
/// Lightsmith touched it. Returns false if telemetry was already on.
pub fn turn_on(cfg: &Path) -> Result<bool, String> { turn_on_with(cfg, false) }

/// [`turn_on`], with game actions on or off.
pub fn turn_on_with(cfg: &Path, actions: bool) -> Result<bool, String> {
    let old = read(cfg)?;
    let new = add_with(&old, actions);
    if new == old {
        return Ok(false);
    }
    let backup = backup_path(cfg);
    if cfg.exists() && !backup.exists() {
        std::fs::copy(cfg, &backup).map_err(|e| format!("The backup couldn't be written ({e}), so nothing was changed."))?;
    }
    write(cfg, &new)?;
    Ok(true)
}

/// Takes our lines out of the user.cfg at `cfg`. Returns false if there was nothing to take out.
pub fn turn_off(cfg: &Path) -> Result<bool, String> {
    if !cfg.exists() {
        return Ok(false);
    }
    let old = read(cfg)?;
    let new = undo(&old);
    if new == old {
        return Ok(false);
    }
    write(cfg, &new)?;
    Ok(true)
}

fn read(cfg: &Path) -> Result<String, String> {
    match std::fs::read(cfg) {
        Ok(b) => String::from_utf8(b).map_err(|_| "This user.cfg isn't plain text, so it was left alone.".to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("The file couldn't be read ({e}).")),
    }
}

/// Writes next to the file and then swaps it in, so a crash never leaves half a file.
fn write(cfg: &Path, text: &str) -> Result<(), String> {
    let mut name = cfg.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".lightsmith-new");
    let tmp = cfg.with_file_name(name);
    std::fs::write(&tmp, text).map_err(|e| format!("The file couldn't be written ({e})."))?;
    std::fs::rename(&tmp, cfg).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("The file couldn't be replaced ({e}).")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CRLF: &str = "r_DisplayInfo = 0\r\n; my comment\r\nsys_MaxFPS = 120\r\n\r\npl_pit.forceSoftwareCursor = 1";

    fn added(before: &str, after: &str) -> Vec<String> {
        let had: Vec<&str> = before.lines().collect();
        after.lines().filter(|l| !had.contains(l)).map(str::to_string).collect()
    }

    #[test]
    fn add_then_undo_gives_back_the_same_file_with_crlf() {
        let on = add(CRLF);
        assert!(is_on(&on));
        assert!(on.starts_with(BEGIN));
        assert!(on.contains("server.game.telemetry.enabled = 1\r\n"));
        assert!(on.contains("server.game.telemetry.trigger.actions.enabled = 0\r\n"));
        assert!(!on.replace("\r\n", "").contains('\n'), "every line end stays CRLF");
        assert!(on.ends_with("pl_pit.forceSoftwareCursor = 1"), "no line end added at the end");
        assert_eq!(undo(&on), CRLF);
        assert!(!is_on(&undo(&on)));
    }

    #[test]
    fn add_then_undo_with_lf_and_empty_files() {
        for x in ["a = 1\n", "a = 1", "", "\n\n", "; only a comment\n"] {
            assert_eq!(undo(&add(x)), x, "{x:?}");
        }
        assert!(add("a = 1\n").ends_with(&format!("{END}\na = 1\n")), "the block goes first, your lines follow as they were");
    }

    #[test]
    fn add_is_idempotent() {
        let once = add(CRLF);
        assert_eq!(add(&once), once);
        assert_eq!(add(&add(&once)), once);
    }

    #[test]
    fn existing_settings_of_ours_are_turned_off_and_brought_back() {
        let x = "a = 1\r\nserver.game.telemetry.trigger.actions.enabled = 1\r\nSERVER.GAME.TELEMETRY.ENABLED 0\r\nb = 2\r\n";
        let on = add(x);
        assert!(on.contains(&format!("{OFF}server.game.telemetry.trigger.actions.enabled = 1\r\n")), "action-pressing never stays on");
        assert!(on.contains(&format!("{OFF}SERVER.GAME.TELEMETRY.ENABLED 0\r\n")));
        let live: Vec<&str> = on.lines().filter(|l| !l.starts_with(';')).collect();
        assert_eq!(live.iter().filter(|l| l.contains("trigger.actions")).count(), 1);
        assert!(live.contains(&"server.game.telemetry.trigger.actions.enabled = 0"));
        assert_eq!(undo(&on), x);
        assert_eq!(add(&on), on);
        let acting = add_with(x, true);
        assert!(acting.contains("server.game.telemetry.trigger.actions.enabled = 1\r\n"), "Voice commands turns game actions on");
        assert_eq!(add(&acting), on, "and turning it off sets them back to 0");
        assert_eq!(undo(&acting), undo(&on));
    }

    #[test]
    fn only_the_telemetry_lines_are_added_and_nothing_for_the_network() {
        let x = "sys_MaxFPS = 120\nsome-network-option = 1\n";
        let new = added(x, &add(x));
        assert_eq!(new, [BEGIN, "server.game.telemetry.enabled = 1", "server.game.telemetry.trigger.actions.enabled = 0", END]);
        assert!(add(x).contains("some-network-option = 1\n"), "lines that aren't ours are left exactly as they were");
        for l in &new {
            let l = l.to_ascii_lowercase();
            assert!(!l.contains("external") && !l.contains("network") && !l.contains("remote"), "{l}");
        }
    }

    #[test]
    fn undo_leaves_foreign_text_alone() {
        for x in [CRLF, "a = 1\n; Lightsmith telemetry: end\n", "x"] {
            assert_eq!(undo(x), x);
        }
    }

    #[test]
    fn backup_sits_next_to_the_file() {
        let p = Path::new("game").join("LIVE").join("user.cfg");
        assert_eq!(backup_path(&p), Path::new("game").join("LIVE").join("user.cfg.lightsmith-backup"));
    }
}
