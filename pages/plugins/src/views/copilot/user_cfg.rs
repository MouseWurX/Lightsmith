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
//! Since Star Citizen 5.0 the game documents these settings (Cloud Imperium's Star Citizen SDK, docs/telemetry-service.md,
//! game version 5.0.0), and every client must send a passphrase. The block therefore also sets
//! `server.game.telemetry.passphrase` to one Lightsmith makes, unless your user.cfg already sets a passphrase of its own,
//! which is then left as it is and used. The live reader reads the passphrase back from the same file
//! ([`passphrase`]), so nothing has to be copied by hand. A passphrase set only in the game's Options menu lives in
//! the game profile instead; TACCO's Passphrase field takes that one. Unproven in our lab, as we have yet to test which
//! of the two the game keeps when both are set. These are startup settings: the game reads them only when it starts.
use std::path::{Path, PathBuf};

/// The settings we write, in order. Telemetry on, game actions off. The passphrase line follows them.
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

/// The setting that holds the passphrase clients must send (game 5.0 and later).
pub const PASS_KEY: &str = "server.game.telemetry.passphrase";

/// The value a setting line sets ("a = b", "a b"), trimmed.
fn value_of(line: &str) -> &str {
    let l = line.trim();
    let end = l.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(l.len());
    l[end..].trim_start().trim_start_matches('=').trim()
}

/// The passphrase this user.cfg gives the game: the last line that sets it, or None.
pub fn passphrase(text: &str) -> Option<String> {
    text.lines().filter(|l| key_of(l).as_deref() == Some(PASS_KEY)).map(value_of).filter(|v| !v.is_empty()).last().map(str::to_string)
}

/// The passphrase the game uses for the channel whose Game.log is `log`: the one set in the game's Options (kept in
/// the profile, LIVE\user\client\0\Profiles\default\attributes.xml, since game 5.0), else the user.cfg line.
pub fn passphrase_beside(log: &Path) -> Option<String> {
    let channel = log.parent()?;
    let profile = channel.join("user").join("client").join("0").join("Profiles").join("default").join("attributes.xml");
    std::fs::read_to_string(profile).ok().and_then(|t| profile_passphrase(&t))
        .or_else(|| std::fs::read_to_string(channel.join("user.cfg")).ok().and_then(|t| passphrase(&t)))
}

/// The telemetry passphrase in the game profile's attributes.xml: the value of the `<Attr name=".." value=".."/>`
/// whose name mentions a passphrase, or None.
pub fn profile_passphrase(xml: &str) -> Option<String> {
    let attr = |tag: &str, key: &str| -> Option<String> {
        let at = tag.find(&format!("{key}=\""))? + key.len() + 2;
        tag[at..].find('"').map(|end| tag[at..at + end].to_string())
    };
    xml.split('<').filter(|t| t.starts_with("Attr ")).find_map(|t| {
        let name = attr(t, "name")?;
        if !name.to_ascii_lowercase().contains("passphrase") { return None; }
        attr(t, "value").map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
    })
}

/// Whether this user.cfg has our block but no passphrase anywhere: written by TACCO before game 5.0.
pub fn needs_passphrase(text: &str) -> bool { is_on(text) && passphrase(text).is_none() }

/// The passphrase in our own block, if it has one.
fn block_passphrase(text: &str) -> Option<String> {
    let mut inside = false;
    let mut found = None;
    for l in text.lines() {
        let bare = l.trim_end_matches('\r');
        if bare == BEGIN { inside = true; continue; }
        if bare == END { inside = false; continue; }
        if inside && key_of(bare).as_deref() == Some(PASS_KEY) { found = Some(value_of(bare).to_string()); }
    }
    found.filter(|v| !v.is_empty())
}

/// A new passphrase: 32 letters and digits from the system's random source. The game takes up to 128 printable
/// characters with no space at either end.
pub fn new_passphrase() -> String {
    const ABC: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let mut raw = [0u8; 32];
    if getrandom::fill(&mut raw).is_err() {
        // No random source: fall back to the hasher's per-process random keys mixed with the clock.
        use std::hash::{BuildHasher, Hasher};
        for (i, b) in raw.iter_mut().enumerate() {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_usize(i);
            h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
            *b = h.finish() as u8;
        }
    }
    raw.iter().map(|b| ABC[*b as usize % ABC.len()] as char).collect()
}

/// Whether the text already has our block.
pub fn is_on(text: &str) -> bool { text.lines().any(|l| l.trim_end_matches('\r') == BEGIN) }

/// The file with telemetry turned on and game actions off. Everything else is kept as it was.
pub fn add(text: &str) -> String { add_with(text, false) }

/// The file with telemetry turned on, and game actions on or off.
pub fn add_with(text: &str, actions: bool) -> String { add_full(text, actions, &new_passphrase()) }

/// [`add_with`], with `fresh` as the passphrase when one has to be made. A passphrase already in our block is kept
/// (so adding twice changes nothing), and none is added when your own lines set one.
pub fn add_full(text: &str, actions: bool, fresh: &str) -> String {
    let pass = block_passphrase(text).unwrap_or_else(|| fresh.trim().to_string());
    let base = undo(text);
    let own_pass = passphrase(&base).is_some();
    let nl = if base.contains("\r\n") || (base.is_empty() && cfg!(windows)) { "\r\n" } else { "\n" };
    let mut out = String::with_capacity(base.len() + 256);
    out.push_str(BEGIN);
    out.push_str(nl);
    for (k, v) in LINES {
        let v = if k.contains("trigger.actions") && actions { "1" } else { v };
        out.push_str(&format!("{k} = {v}{nl}"));
    }
    if !own_pass && !pass.is_empty() {
        out.push_str(&format!("{PASS_KEY} = {pass}{nl}"));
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

    const PASS: &str = "TestPass23abc";
    fn a(x: &str) -> String { add_full(x, false, PASS) }
    fn aw(x: &str, actions: bool) -> String { add_full(x, actions, PASS) }

    const CRLF: &str = "r_DisplayInfo = 0\r\n; my comment\r\nsys_MaxFPS = 120\r\n\r\npl_pit.forceSoftwareCursor = 1";

    fn added(before: &str, after: &str) -> Vec<String> {
        let had: Vec<&str> = before.lines().collect();
        after.lines().filter(|l| !had.contains(l)).map(str::to_string).collect()
    }

    #[test]
    fn add_then_undo_gives_back_the_same_file_with_crlf() {
        let on = a(CRLF);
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
            assert_eq!(undo(&a(x)), x, "{x:?}");
        }
        assert!(a("a = 1\n").ends_with(&format!("{END}\na = 1\n")), "the block goes first, your lines follow as they were");
    }

    #[test]
    fn add_is_idempotent() {
        let once = a(CRLF);
        assert_eq!(a(&once), once);
        assert_eq!(a(&a(&once)), once);
    }

    #[test]
    fn existing_settings_of_ours_are_turned_off_and_brought_back() {
        let x = "a = 1\r\nserver.game.telemetry.trigger.actions.enabled = 1\r\nSERVER.GAME.TELEMETRY.ENABLED 0\r\nb = 2\r\n";
        let on = a(x);
        assert!(on.contains(&format!("{OFF}server.game.telemetry.trigger.actions.enabled = 1\r\n")), "action-pressing never stays on");
        assert!(on.contains(&format!("{OFF}SERVER.GAME.TELEMETRY.ENABLED 0\r\n")));
        let live: Vec<&str> = on.lines().filter(|l| !l.starts_with(';')).collect();
        assert_eq!(live.iter().filter(|l| l.contains("trigger.actions")).count(), 1);
        assert!(live.contains(&"server.game.telemetry.trigger.actions.enabled = 0"));
        assert_eq!(undo(&on), x);
        assert_eq!(a(&on), on);
        let acting = aw(x, true);
        assert!(acting.contains("server.game.telemetry.trigger.actions.enabled = 1\r\n"), "Voice commands turns game actions on");
        assert_eq!(a(&acting), on, "and turning it off sets them back to 0");
        assert_eq!(undo(&acting), undo(&on));
    }

    #[test]
    fn only_the_telemetry_lines_are_added_and_nothing_for_the_network() {
        let x = "sys_MaxFPS = 120\nsome-network-option = 1\n";
        let new = added(x, &a(x));
        assert_eq!(new, [BEGIN, "server.game.telemetry.enabled = 1", "server.game.telemetry.trigger.actions.enabled = 0", "server.game.telemetry.passphrase = TestPass23abc", END]);
        assert!(a(x).contains("some-network-option = 1\n"), "lines that aren't ours are left exactly as they were");
        for l in &new {
            let l = l.to_ascii_lowercase();
            assert!(!l.contains("external") && !l.contains("network") && !l.contains("remote"), "{l}");
        }
    }

    #[test]
    fn a_passphrase_is_made_once_and_yours_is_kept() {
        let on = a("a = 1\n");
        assert_eq!(passphrase(&on).as_deref(), Some(PASS));
        assert_eq!(add_full(&on, true, "Other"), aw("a = 1\n", true), "the passphrase in the block is kept");
        assert_eq!(passphrase(&add_with(&on, false)).as_deref(), Some(PASS), "a real new one is not made twice");
        let mine = "server.game.telemetry.passphrase = MySecret123\r\n";
        let on = a(mine);
        assert_eq!(on.matches("passphrase").count(), 1, "yours stays the only one: {on}");
        assert!(on.ends_with(mine), "and is left on, as it was");
        assert_eq!(passphrase(&on).as_deref(), Some("MySecret123"));
        assert_eq!(undo(&on), mine);
        assert_eq!(passphrase("; server.game.telemetry.passphrase = old\nserver.game.telemetry.passphrase  x y \n").as_deref(), Some("x y"));
        assert_eq!(passphrase("server.game.telemetry.passphrase =\n"), None);
    }

    #[test]
    fn new_passphrases_are_long_and_differ() {
        let (p, q) = (new_passphrase(), new_passphrase());
        assert_eq!(p.len(), 32);
        assert!(p.bytes().all(|b| b.is_ascii_alphanumeric()));
        assert_ne!(p, q);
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

    #[test]
    fn the_games_own_passphrase_comes_from_its_profile() {
        let xml = "<Attributes Version=\"1\">\n <Attr name=\"HeadtrackingSource\" value=\"0\"/>\n <Attr name=\"GameTelemetryPassphrase\" value=\"Abc123\"/>\n</Attributes>";
        assert_eq!(profile_passphrase(xml).as_deref(), Some("Abc123"));
        assert_eq!(profile_passphrase("<Attributes><Attr name=\"Fov\" value=\"90\"/></Attributes>"), None);
        assert_eq!(profile_passphrase("<Attr name=\"TelemetryPassphrase\" value=\"\"/>"), None, "an empty one is no passphrase");
        let dir = std::env::temp_dir().join(format!("lightsmith-profile-{}", std::process::id()));
        let prof = dir.join("LIVE").join("user").join("client").join("0").join("Profiles").join("default");
        std::fs::create_dir_all(&prof).unwrap();
        std::fs::write(dir.join("LIVE").join("user.cfg"), "server.game.telemetry.passphrase = FromCfg\n").unwrap();
        let log = dir.join("LIVE").join("Game.log");
        assert_eq!(passphrase_beside(&log).as_deref(), Some("FromCfg"), "user.cfg when the profile has none");
        std::fs::write(prof.join("attributes.xml"), xml).unwrap();
        assert_eq!(passphrase_beside(&log).as_deref(), Some("Abc123"), "the game's own wins");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
