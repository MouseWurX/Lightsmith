// Where Bob's files are, worked out the way src/config.js loadConfig does, from the same environment keys. The keys
// are passed in (`env`), so tests never read the real computer's.
//
//   BOB_CONFIG     config.json (Node: else the source folder's config.json; Lightsmith has no source folder, so the
//                  home's own config.json)
//   BOB_AGENT_DIR  Bob's home (else config.json's agentDir, else the folder holding config.json)

use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Home {
    pub config_file: PathBuf,
    /// Bob's home (cfg.agentDir).
    pub agent_dir: PathBuf,
    /// inn (cfg.innDir): Bob's working files.
    pub inn_dir: PathBuf,
    /// inn/bob (cfg.dataDir): settings.json, chats, and Bob's own records.
    pub data_dir: PathBuf,
}

impl Home {
    pub fn from_env(env: &dyn Fn(&str) -> Option<String>) -> Result<Home, String> {
        let agent = env("BOB_AGENT_DIR").filter(|s| !s.is_empty()).map(PathBuf::from);
        let config_file = match env("BOB_CONFIG").filter(|s| !s.is_empty()) {
            Some(f) => PathBuf::from(f),
            None => agent.clone().ok_or("set BOB_CONFIG or BOB_AGENT_DIR")?.join("config.json"),
        };
        let cfg = read_json(&config_file).unwrap_or(Value::Null);
        Ok(Home::new(config_file, agent, &cfg))
    }

    /// `agent` wins over config.json's agentDir; innDir from config.json wins over agent/inn, as in Node.
    pub fn new(config_file: PathBuf, agent: Option<PathBuf>, cfg: &Value) -> Home {
        let s = |k: &str| cfg.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(PathBuf::from);
        let agent_dir = agent
            .or_else(|| s("agentDir"))
            .unwrap_or_else(|| config_file.parent().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default());
        let inn_dir = s("innDir").unwrap_or_else(|| agent_dir.join("inn"));
        let data_dir = inn_dir.join("bob");
        Home { config_file, agent_dir, inn_dir, data_dir }
    }

    pub fn settings_file(&self) -> PathBuf {
        self.data_dir.join("settings.json")
    }
}

/// Reads a JSON file the way util.js readJsonFile does: a leading byte-order mark is dropped.
pub fn read_json(p: &Path) -> Option<Value> {
    let t = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(t.strip_prefix('\u{feff}').unwrap_or(&t)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_dir_key_wins_and_inn_sits_inside_it() {
        let h = Home::new("c/config.json".into(), Some("home".into()), &serde_json::json!({ "agentDir": "other" }));
        assert_eq!(h.agent_dir, PathBuf::from("home"));
        assert_eq!(h.data_dir, PathBuf::from("home").join("inn").join("bob"));
        let h = Home::new("c/config.json".into(), None, &serde_json::json!({ "agentDir": "other", "innDir": "x" }));
        assert_eq!((h.agent_dir, h.inn_dir), (PathBuf::from("other"), PathBuf::from("x")));
    }

    #[test]
    fn with_no_keys_set_it_says_what_is_missing() {
        assert!(Home::from_env(&|_| None).is_err());
    }
}
