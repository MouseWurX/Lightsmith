//! Lightsmith's own preferences file (prefs.json): the switches that belong to the window rather than the brain
//! (Bob kept them in its web page's storage). One shared copy per program, so the settings page and the window read
//! and write the same values: Settings saves a switch, the window acts on it the next frame.
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Debug, Default)]
pub struct LocalPrefs {
    pub path: Option<PathBuf>,
    values: Arc<Mutex<Map<String, Value>>>,
    /// Goes up with every change, so a reader can tell it has to look again.
    changes: Arc<AtomicU64>,
}

impl LocalPrefs {
    /// `LIGHTSMITH_PREFS`, or prefs.json in the platform's settings folder.
    pub fn default_path() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("LIGHTSMITH_PREFS") { return Some(p.into()); }
        let base = if cfg!(windows) { std::env::var_os("APPDATA").map(PathBuf::from) }
            else if cfg!(target_os = "macos") { std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support")) }
            else { std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))) };
        base.map(|b| b.join("Lightsmith").join("prefs.json"))
    }

    /// Reads the file at `path` (nothing, or a file that isn't JSON, is an empty set). `None` keeps nothing on disk.
    pub fn open(path: Option<PathBuf>) -> Self {
        let values = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str::<Value>(&t.replace('\r', "")).ok())
            .and_then(|v| v.as_object().cloned()).unwrap_or_default();
        LocalPrefs { path, values: Arc::new(Mutex::new(values)), changes: Arc::new(AtomicU64::new(0)) }
    }

    /// The program's one copy, at `default_path`, opened on first use.
    pub fn shared() -> Self {
        static ONE: OnceLock<LocalPrefs> = OnceLock::new();
        ONE.get_or_init(|| LocalPrefs::open(LocalPrefs::default_path())).clone()
    }

    pub fn get(&self, key: &str) -> Option<Value> { self.values.lock().ok()?.get(key).cloned() }

    /// A switch, or `default` when it was never set.
    pub fn on(&self, key: &str, default: bool) -> bool { self.get(key).and_then(|v| v.as_bool()).unwrap_or(default) }

    pub fn values(&self) -> Map<String, Value> { self.values.lock().map(|m| m.clone()).unwrap_or_default() }

    /// How many changes so far; compare with an earlier answer to see whether anything changed since.
    pub fn changes(&self) -> u64 { self.changes.load(Ordering::Relaxed) }

    /// Keeps `v` and writes the file. The value is kept in memory even when the write fails.
    pub fn set(&self, key: &str, v: Value) -> Result<(), String> {
        let all = {
            let mut m = self.values.lock().map_err(|_| "The preferences are unavailable.".to_string())?;
            if m.get(key) == Some(&v) { return Ok(()); }
            m.insert(key.into(), v);
            m.clone()
        };
        self.changes.fetch_add(1, Ordering::Relaxed);
        let Some(p) = &self.path else { return Ok(()) };
        if let Some(d) = p.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        // Written beside and moved into place, so a crash mid-write never leaves half a file.
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&all).unwrap_or_default()).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, p).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn copies_share_one_set_and_the_file_keeps_it() {
        let dir = std::env::temp_dir().join(format!("lightsmith-shell-prefs-{}", std::process::id()));
        let file = dir.join("prefs.json");
        let a = LocalPrefs::open(Some(file.clone()));
        let b = a.clone();
        let before = b.changes();
        a.set("bob-speak", json!(true)).unwrap();
        assert!(b.on("bob-speak", false));
        assert!(b.changes() > before);
        let n = b.changes();
        a.set("bob-speak", json!(true)).unwrap();
        assert_eq!(b.changes(), n, "the same value again is no change");
        assert!(LocalPrefs::open(Some(file)).on("bob-speak", false));
        assert!(!LocalPrefs::open(None).on("bob-speak", false));
        let _ = std::fs::remove_dir_all(dir);
    }
}
