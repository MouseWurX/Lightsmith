//! Finding the game's telemetry server: the game writes its address into Game.log about 20 seconds after it starts,
//! in the channel folder (LIVE, PTU, ...). The port is assigned by the game, so it is read, never assumed. Only the
//! address the log names is ever connected to; no port is scanned or probed.
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Channel folders the game installs, newest log wins.
pub const CHANNELS: &[&str] = &["LIVE", "PTU", "EPTU", "TECH-PREVIEW", "HOTFIX"];

/// Where the RSI Launcher puts the game unless you chose another place.
pub const DEFAULT_GAME_DIR: &str = r"C:\Program Files\Roberts Space Industries\StarCitizen";

/// The address the server is on now, from the text of a Game.log: the last "running on" or "listens on" line, unless
/// a "stopped" line came after it. An address on every network (0.0.0.0 or [::]) is reached on this computer.
pub fn address(log: &str) -> Option<String> {
    let mut at: Option<String> = None;
    for line in log.lines() {
        if line.contains("Local services server stopped") {
            at = None;
        } else if let Some(a) = after(line, "Local services server is running on ").or_else(|| after(line, "Local services server listens on ")) {
            let a = a.trim_end_matches(':');
            at = Some(match a.rsplit_once(':') {
                Some((host, port)) if matches!(host, "0.0.0.0" | "[::]") => format!("127.0.0.1:{port}"),
                _ => a.to_string(),
            });
        }
    }
    at.filter(|a| local(a))
}

fn after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let i = line.find(key)?;
    line[i + key.len()..].split_whitespace().next()
}

/// Only an address on this computer is used: the stream carries no sign-in, so it is never read over a network.
fn local(a: &str) -> bool {
    match a.rsplit_once(':') {
        Some((host, port)) => matches!(host, "127.0.0.1" | "localhost" | "[::1]") && port.parse::<u16>().is_ok_and(|p| p > 0),
        None => false,
    }
}

/// The game's channel folders under `game_dir` that have a Game.log, newest first.
pub fn logs(game_dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = CHANNELS.iter().filter_map(|c| {
        let p = game_dir.join(c).join("Game.log");
        let t = std::fs::metadata(&p).ok()?.modified().ok()?;
        Some((t, p))
    }).collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, p)| p).collect()
}

/// Largest Game.log read when looking for the address (the line is near the top; a long session's log is tens of MB).
const MAX_LOG: u64 = 128 * 1024 * 1024;

/// The server's address from the newest Game.log under `game_dir`, with the log it came from.
pub fn find(game_dir: &Path) -> Result<(String, PathBuf), String> {
    let logs = logs(game_dir);
    let Some(log) = logs.first() else {
        return Err(format!("No Game.log in {}. Start the game once, or set the game folder.", game_dir.display()));
    };
    let md = std::fs::metadata(log).map_err(|e| format!("Game.log couldn't be read ({e})."))?;
    if md.len() > MAX_LOG {
        return Err("Game.log is larger than 128 MB; restart the game to start a new one.".into());
    }
    let bytes = std::fs::read(log).map_err(|e| format!("Game.log couldn't be read ({e})."))?;
    match address(&String::from_utf8_lossy(&bytes)) {
        Some(a) => Ok((a, log.clone())),
        None => Err("The game isn't sending telemetry yet. It starts about 20 seconds after the game, once telemetry is on in user.cfg.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNNING: &str = "<2026-11-20T17:41:28.168Z> [Notice] <GameTelemetry> Local services server is running on 127.0.0.1:2942 [Team_GameServices][Services]";

    #[test]
    fn the_address_comes_from_the_latest_line() {
        assert_eq!(address(RUNNING).as_deref(), Some("127.0.0.1:2942"));
        let log = format!("startup\n{RUNNING}\n<x> [Notice] <GameTelemetry> Client connected (id=1 total=1)\r\n");
        assert_eq!(address(&log).as_deref(), Some("127.0.0.1:2942"));
        let stopped = format!("{RUNNING}\n<x> [Notice] <GameTelemetry> Local services server stopped [Team_GameServices]");
        assert_eq!(address(&stopped), None);
        let again = format!("{stopped}\n{}", RUNNING.replace("2942", "3001"));
        assert_eq!(address(&again).as_deref(), Some("127.0.0.1:3001"));
        assert_eq!(address("nothing here"), None);
    }

    #[test]
    fn an_open_to_the_network_server_is_read_on_this_computer_only() {
        let lan = "<x> [Notice] <GameTelemetry> Local services server listens on 0.0.0.0:2942: other computers on the network can read telemetry";
        assert_eq!(address(lan).as_deref(), Some("127.0.0.1:2942"));
        let far = "Local services server is running on 192.168.1.20:2942 [x]";
        assert_eq!(address(far), None, "never read telemetry from another computer");
        assert_eq!(address("Local services server is running on 127.0.0.1:notaport"), None);
    }

    #[test]
    fn the_newest_channel_log_is_used() {
        let dir = std::env::temp_dir().join(format!("tacco-discover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for c in ["LIVE", "PTU"] { std::fs::create_dir_all(dir.join(c)).unwrap(); }
        assert!(find(&dir).unwrap_err().contains("No Game.log"));
        std::fs::write(dir.join("LIVE/Game.log"), "old session, no server").unwrap();
        assert!(find(&dir).unwrap_err().contains("isn't sending telemetry yet"));
        let old = std::fs::File::options().write(true).open(dir.join("LIVE/Game.log")).unwrap();
        old.set_modified(SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
        std::fs::write(dir.join("PTU/Game.log"), RUNNING).unwrap();
        let (a, log) = find(&dir).unwrap();
        assert_eq!(a, "127.0.0.1:2942");
        assert!(log.ends_with("PTU/Game.log") || log.ends_with(r"PTU\Game.log"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
