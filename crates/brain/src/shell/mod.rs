// The app shell's routes (slice 11 of the Rust-brain-only plan): what Lightsmith's window, its updates and the
// computer around it ask of the brain. Each file ports one part of Bob's server.js and the modules it loads.
//
// | File | Routes |
// |---|---|
// | window.rs | the window's line; POST /api/window-front, /window-bar, /watchdog/restart, /quit, /wake |
// | open.rs | POST /api/open, /open-at, /clipboard; GET /api/file/doc, /file/pdf |
// | save.rs | POST /api/save-as, /diagram/save |
// | help_bundle.rs | GET and POST /api/help-bundle |
// | update.rs | GET /api/update/check, POST /update/start, /update/restart; GET and POST /api/uninstall |
// | coding_agents.rs | GET and POST /api/coding-agents, its hook, ask and per-agent routes |

pub mod coding_agents;
pub mod help_bundle;
pub mod open;
pub mod save;
pub mod update;
pub mod window;

/// What a route that changes this computer answers to a phone or another computer.
pub const LOCAL_ONLY: &str = "Only on this computer itself.";

/// path.basename.
pub fn base(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}
