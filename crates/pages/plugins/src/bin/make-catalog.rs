//! Writes crates/pages/plugins/catalog/catalog.json from the plugin folders beside it, pinning every file by size and
//! sha256. Run after changing a plugin:  cargo run -p lightsmith-page-plugins --bin lightsmith-make-catalog [BASE_URL]
//! BASE_URL is where the catalog folder is served (default: the public MouseWurX/Lightsmith-plugins repository, which mirrors this folder).
use lightsmith_page_plugins::{rules, store};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const ORDER: &[&str] = &["games", "adventure", "journey", "star-citizen", "game-macros", "everyday", "email-automations",
    "calendar-automations", "office-automations", "file-automations", "web-automations"];
const BASE: &str = "https://raw.githubusercontent.com/MouseWurX/Lightsmith-plugins/HEAD";

fn files(dir: &Path, rel: &str, out: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir.join(rel)).expect("plugin folder").flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        if e.file_type().unwrap().is_dir() { files(dir, &r, out) } else { out.push(r) }
    }
}

fn main() {
    let base = std::env::args().nth(1).unwrap_or_else(|| BASE.to_string());
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("catalog");
    let mut plugins = Vec::new();
    for id in ORDER {
        let dir = root.join(id);
        let m = rules::parse_manifest(&std::fs::read_to_string(dir.join("plugin.json")).expect("plugin.json"), id)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        let mut list = Vec::new();
        files(&dir, "", &mut list);
        let fl: Vec<Value> = list.iter().map(|p| {
            let b = std::fs::read(dir.join(p)).unwrap();
            json!({ "path": p, "url": format!("{base}/{id}/{p}"), "sha256": store::sha256_hex(&b), "size": b.len() })
        }).collect();
        let mut e = json!({ "id": m.id, "name": m.name, "version": m.version, "description": m.description,
                            "permissions": m.permissions, "files": fl });
        if !m.platforms.is_empty() { e["platforms"] = json!(m.platforms); }
        plugins.push(e);
    }
    let text = serde_json::to_string_pretty(&json!({ "version": 1, "plugins": plugins })).unwrap() + "\n";
    rules::parse_catalog(&text).expect("the new catalog reads back");
    std::fs::write(root.join("catalog.json"), text).unwrap();
    println!("wrote {}", root.join("catalog.json").display());
}
