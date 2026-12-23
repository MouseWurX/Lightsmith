//! A plugin's page file (named in plugin.json "pages"), which puts one page in the rail:
//!
//!   { "id": "games", "title": "Games", "icon": "gamepad", "view": "games", "data": { ... } }
//!
//! - id: the plugin's id, or the plugin's id plus "-" and more ("adventure-journal"), so plugins can't take each
//!   other's pages or a core page.
//! - title: the rail's word for it, 1-24 characters.
//! - icon: a line icon name from crates/ui/line-icons.js (an unknown one shows the plugin icon).
//! - view: which of Lightsmith's plugin views draws it (views::KNOWN). Lightsmith draws everything itself on the
//!   CPU with no web engine, so a plugin brings data and settings, not code: a view it names that this Lightsmith
//!   doesn't have shows "needs a newer Lightsmith" instead.
//! - data: optional, handed to the view as is (word lists, callout rules, ...), up to the file's 256 KB.
use crate::rules;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone)]
pub struct PageSpec {
    /// The plugin's id.
    pub plugin: String,
    /// The plugin's name, for messages.
    pub plugin_name: String,
    pub id: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    pub view: String,
    /// The plugin's folder, for the view's own files.
    pub dir: PathBuf,
    pub data: Value,
}

const MAX_PAGE_BYTES: u64 = 256 * 1024;

/// Page ids, titles and icons live as long as the window. Each distinct text is kept once, so installing and
/// removing a plugin again and again costs nothing more.
pub fn intern(s: &str) -> &'static str {
    static SEEN: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    if let Some(v) = m.get(s) {
        return v;
    }
    let v: &'static str = Box::leak(s.to_string().into_boxed_str());
    m.insert(s.to_string(), v);
    v
}

/// Reads one page file of an installed plugin.
pub fn read(m: &rules::Manifest, plugin_dir: &Path, page: &str) -> Result<PageSpec, String> {
    rules::valid_inner_path("page", page)?;
    let file = plugin_dir.join(page);
    let md = std::fs::symlink_metadata(&file).map_err(|_| format!("{page} is missing"))?;
    if !md.is_file() || md.len() > MAX_PAGE_BYTES {
        return Err(format!("{page} must be a plain file of at most 256 KB"));
    }
    let raw = std::fs::read_to_string(&file).map_err(|e| format!("{page} can't be read ({e})"))?;
    parse(m, plugin_dir, &raw).map_err(|e| format!("{page}: {e}"))
}

pub fn parse(m: &rules::Manifest, plugin_dir: &Path, raw: &str) -> Result<PageSpec, String> {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("isn't valid JSON ({e})"))?;
    let o = v.as_object().ok_or("must be one JSON object")?;
    if let Some(k) = o.keys().find(|k| !["id", "title", "icon", "view", "data"].contains(&k.as_str())) {
        return Err(format!("unknown key \"{k}\""));
    }
    let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string).ok_or(format!("\"{k}\" must be text"));
    let id = s("id")?;
    if id != m.id && !id.strip_prefix(&format!("{}-", m.id)).is_some_and(|rest| !rest.is_empty()) {
        return Err(format!("page id \"{id}\" must be \"{}\" or start with \"{}-\"", m.id, m.id));
    }
    rules::valid_id(&id)?;
    let title = s("title")?;
    let n = title.trim().chars().count();
    if n == 0 || n > 24 || title.chars().any(|c| c.is_control()) {
        return Err("title must be 1 to 24 characters".into());
    }
    let icon = s("icon")?;
    let icon = if lightsmith_ui::icons::body(&icon).is_some() { icon } else { "puzzle".to_string() };
    let view = s("view")?;
    Ok(PageSpec {
        plugin: m.id.clone(),
        plugin_name: m.name.clone(),
        id: intern(&id),
        title: intern(title.trim()),
        icon: intern(&icon),
        view,
        dir: plugin_dir.to_path_buf(),
        data: o.get("data").cloned().unwrap_or(Value::Null),
    })
}
