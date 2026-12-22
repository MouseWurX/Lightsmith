// Which Bob a parity test compares against. Only BOB_APP names one: a Bob checkout that happens to sit nearby is never
// picked up by itself, so a branch with its own changes can't fail (or pass) the test by accident. Without BOB_APP the
// recorded answers stand in, and tests/golden/BOB-COMMIT.txt says which Bob they came from.

use std::path::{Path, PathBuf};
use std::process::Command;

pub fn app(marker: &str) -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("BOB_APP")?);
    assert!(p.join(marker).is_file(), "BOB_APP={} is not Bob's app folder (no {marker})", p.display());
    // Canonical, so the path Node reports matches the one scrubbed from its answers.
    Some(p.canonicalize().unwrap_or(p))
}

/// "<commit>" or "<commit> with uncommitted changes", or "unknown" outside a git checkout.
pub fn commit(app: &Path) -> String {
    let git = |args: &[&str]| Command::new("git").arg("-C").arg(app).args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    match git(&["rev-parse", "HEAD"]) {
        Some(c) if git(&["status", "--porcelain", "--", "."]).is_some_and(|s| !s.is_empty()) => format!("{c} with uncommitted changes"),
        Some(c) => c,
        None => "unknown".into(),
    }
}

pub fn recorded(golden_dir: &Path) -> String {
    std::fs::read_to_string(golden_dir.join("BOB-COMMIT.txt")).map(|s| s.trim().to_string()).unwrap_or_else(|_| "unknown".into())
}

pub fn record(golden_dir: &Path, app: &Path) {
    std::fs::create_dir_all(golden_dir).unwrap();
    std::fs::write(golden_dir.join("BOB-COMMIT.txt"), commit(app) + "\n").unwrap();
}

/// One line for the test's output and its failure message.
pub fn against(app: Option<&Path>, golden_dir: &Path) -> String {
    match app {
        Some(a) => format!("compared live with Bob {} at {} (answers recorded from Bob {})", commit(a), a.display(), recorded(golden_dir)),
        None => format!("compared with the answers recorded from Bob {} (set BOB_APP to compare live)", recorded(golden_dir)),
    }
}
