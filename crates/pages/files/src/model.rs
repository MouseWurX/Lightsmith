//! What the Files page shows, read from the brain's answers, with no drawing and no network: the made-files list
//! (`GET /api/made`), the References shelf (`GET /api/refs`), their filters, and the wording of sizes, dates and
//! errors. Everything here is plain data so the tests can check it directly.
use serde_json::Value;

// ---------- Made files ----------

/// One file the assistant made or saved, as `GET /api/made` lists it (newest first).
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub path: String,
    pub name: String,
    /// image, video, audio, document, model, folder or file.
    pub kind: String,
    pub bytes: u64,
    /// When it was made, in ms since 1970.
    pub at: u64,
    /// The tool that made it (painter, write_file, ...), may be empty.
    pub tool: String,
    /// A song's or sound's title, when the list keeps one.
    pub title: String,
    /// Whether the brain lets the window open it with its own app (programs, scripts and web pages stay shut).
    pub can_open: bool,
    /// How a 3D model was made in Blender: "blend", "mesh" or empty.
    pub way: String,
}

impl Made {
    pub fn from(v: &Value) -> Option<Made> {
        let path = v.get("path").and_then(Value::as_str)?.to_string();
        if path.is_empty() { return None; }
        let name = v.get("name").and_then(Value::as_str).map(String::from)
            .unwrap_or_else(|| path.rsplit(['/', '\\']).next().unwrap_or(&path).to_string());
        Some(Made {
            name,
            kind: v.get("kind").and_then(Value::as_str).unwrap_or("file").to_string(),
            bytes: v.get("bytes").and_then(Value::as_u64).unwrap_or(0),
            at: v.get("at").and_then(Value::as_f64).map(|f| f.max(0.0) as u64).unwrap_or(0),
            tool: v.get("tool").and_then(Value::as_str).unwrap_or("").to_string(),
            title: v.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string(),
            can_open: v.get("canOpen").and_then(Value::as_bool).unwrap_or(false),
            way: v.get("way").and_then(Value::as_str).unwrap_or("").to_string(),
            path,
        })
    }

    /// The list from `GET /api/made`; entries with no path are left out.
    pub fn list(v: &Value) -> Vec<Made> { v.as_array().map(|a| a.iter().filter_map(Made::from).collect()).unwrap_or_default() }

    /// The name shown first: a song's title when it has one, else the file name.
    pub fn display(&self) -> &str { if self.title.is_empty() { &self.name } else { &self.title } }

    /// Its kind, with how a 3D model was made.
    pub fn kind_name(&self) -> &'static str {
        match self.way.as_str() { "blend" => "Smooth blend 3D model", "mesh" => "Mesh 3D model", _ => kind_label(&self.kind) }
    }

    pub fn has_thumb(&self) -> bool { matches!(self.kind.as_str(), "image" | "video") }

    /// "Image · 2.4 MB · 3 h ago" (folders have no size).
    pub fn detail(&self, now_ms: u64) -> String {
        let mut parts = vec![self.kind_name().to_string()];
        if self.kind != "folder" { parts.push(size(self.bytes)); }
        let when = ago(now_ms, self.at);
        if !when.is_empty() { parts.push(when); }
        parts.join(" · ")
    }
}

/// The made-file filters, in the order the page shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MadeKind { All, Image, Video, Audio, Document, Model, Blend, Mesh, Other }

impl MadeKind {
    pub const ALL: [MadeKind; 9] = [MadeKind::All, MadeKind::Image, MadeKind::Video, MadeKind::Audio, MadeKind::Document, MadeKind::Model, MadeKind::Blend, MadeKind::Mesh, MadeKind::Other];
    pub fn label(self) -> &'static str {
        match self {
            MadeKind::All => "All", MadeKind::Image => "Images", MadeKind::Video => "Videos", MadeKind::Audio => "Audio",
            MadeKind::Document => "Documents", MadeKind::Model => "3D models", MadeKind::Blend => "Smooth blend", MadeKind::Mesh => "Mesh", MadeKind::Other => "Other",
        }
    }
    pub fn takes(self, m: &Made) -> bool {
        let kind = m.kind.as_str();
        match self {
            MadeKind::Blend => m.way == "blend", MadeKind::Mesh => m.way == "mesh",
            MadeKind::All => true,
            MadeKind::Image => kind == "image", MadeKind::Video => kind == "video", MadeKind::Audio => kind == "audio",
            MadeKind::Document => kind == "document", MadeKind::Model => kind == "model",
            MadeKind::Other => !matches!(kind, "image" | "video" | "audio" | "document" | "model"),
        }
    }
}

/// The singular name of a made file's kind.
pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "image" => "Image", "video" => "Video", "audio" => "Audio", "document" => "Document", "model" => "3D model",
        "folder" => "Folder", "text" => "Text", _ => "File",
    }
}

/// What made a file, in standard terms; empty for tools with no plain name.
pub fn tool_label(tool: &str) -> &'static str {
    match tool {
        "painter" | "make_image" | "img_gen" => "Image generation",
        "vid_gen" | "make_video" => "Video generation",
        "write_file" | "edit_file" => "File tools",
        "save_spreadsheet" => "Spreadsheets",
        "convert_file" => "File conversion",
        "office_make" | "office_edit" => "Office documents",
        "strip_metadata" => "Metadata removal",
        "save_as" => "Save as",
        "model3d" | "parts3d" => "3D modelling",
        "song" | "music" | "make_song" => "Music generation",
        _ => "",
    }
}

/// Every word must be in the name (or the song title), any case.
pub fn matches(words: &str, hay: &[&str]) -> bool {
    let hay: Vec<String> = hay.iter().map(|h| h.to_lowercase()).collect();
    words.split_whitespace().map(str::to_lowercase).all(|w| hay.iter().any(|h| h.contains(&w)))
}

/// The made files shown under a filter and a search, as indexes into `all`.
pub fn shown_made(all: &[Made], kind: MadeKind, words: &str) -> Vec<usize> {
    (0..all.len()).filter(|&i| kind.takes(&all[i]) && matches(words, &[&all[i].name, &all[i].title])).collect()
}

// ---------- References ----------

/// The shelf's kinds, in the order the page groups them, with their headings.
pub const REF_KINDS: [(&str, &str); 5] = [("character", "Characters"), ("scene", "Scenes"), ("style", "Styles"), ("object", "Objects"), ("chat", "From chats")];

/// The singular name of a reference's kind.
pub fn ref_kind_label(kind: &str) -> &'static str {
    match kind { "character" => "Character", "scene" => "Scene", "style" => "Style", "object" => "Object", _ => "From chats" }
}

/// One picture on the References shelf, as `GET /api/refs` lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ref {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub notes: String,
    /// The picture's address on the brain (`/refs/<file>`).
    pub url: String,
    /// "2026-12-01".
    pub added: String,
    pub width: u32,
    pub height: u32,
    /// What a vision model saw in it, kept by the brain.
    pub seen: String,
}

impl Ref {
    pub fn from(v: &Value) -> Option<Ref> {
        let id = v.get("id").and_then(Value::as_str)?.to_string();
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0) as u32;
        let url = match s("url") { u if !u.is_empty() => u, _ => format!("/refs/{}", s("file")) };
        let kind = match s("kind") { k if REF_KINDS.iter().any(|r| r.0 == k) => k, _ => "chat".into() };
        Some(Ref { id, name: s("name"), kind, notes: s("notes"), url, added: s("added"), width: n("width"), height: n("height"), seen: s("seen") })
    }

    pub fn list(v: &Value) -> Vec<Ref> { v.as_array().map(|a| a.iter().filter_map(Ref::from).collect()).unwrap_or_default() }

    /// "1024 × 768 px · Added 1 Dec 2026".
    pub fn detail(&self) -> String {
        let mut parts = Vec::new();
        if self.width > 0 && self.height > 0 { parts.push(format!("{} × {} px", self.width, self.height)); }
        if let Some(d) = date(&self.added) { parts.push(format!("Added {}", d)); }
        parts.join(" · ")
    }
}

/// The shelf's filter: every kind, or one.
pub fn shown_refs(all: &[Ref], kind: Option<&str>, words: &str) -> Vec<usize> {
    (0..all.len()).filter(|&i| kind.is_none_or(|k| all[i].kind == k) && matches(words, &[&all[i].name, &all[i].notes])).collect()
}

/// The shelf grouped by kind in shelf order, newest last as the brain keeps them; empty groups left out.
pub fn grouped(all: &[Ref], shown: &[usize]) -> Vec<(&'static str, Vec<usize>)> {
    REF_KINDS.iter().filter_map(|(k, label)| {
        let g: Vec<usize> = shown.iter().copied().filter(|&i| all[i].kind == *k).collect();
        (!g.is_empty()).then_some((*label, g))
    }).collect()
}

/// A reference's name from a picked file: the file's name without its extension, at most 60 characters.
pub fn name_from_file(file: &str) -> String {
    let base = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let stem = base.rsplit_once('.').map(|(s, _)| s).filter(|s| !s.is_empty()).unwrap_or(base);
    stem.replace(['_', '-'], " ").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect()
}

/// Whether a dropped or picked file is a picture the shelf keeps.
pub fn is_picture(file: &str) -> bool {
    let l = file.to_lowercase();
    [".png", ".jpg", ".jpeg", ".webp"].iter().any(|e| l.ends_with(e))
}

// ---------- Wording ----------

/// "512 B", "4.2 KB", "18.4 MB", "2.1 GB".
pub fn size(bytes: u64) -> String {
    const U: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 { return format!("{} B", bytes); }
    let mut v = bytes as f64 / 1000.0;
    let mut i = 0;
    while v >= 1000.0 && i < U.len() - 1 { v /= 1000.0; i += 1; }
    if v >= 100.0 { format!("{:.0} {}", v, U[i]) } else { format!("{:.1} {}", v, U[i]) }
}

/// "Just now", "5 min ago", "3 h ago", "Yesterday", "4 days ago", "12 weeks ago" (the chat list's wording).
pub fn ago(now_ms: u64, then_ms: u64) -> String {
    if then_ms == 0 { return String::new(); }
    let m = now_ms.saturating_sub(then_ms) / 60_000;
    match m {
        0 => "Just now".into(),
        1..=59 => format!("{} min ago", m),
        60..=1439 => format!("{} h ago", m / 60),
        1440..=2879 => "Yesterday".into(),
        2880..=20159 => format!("{} days ago", m / 1440),
        20160..=524159 => format!("{} weeks ago", m / 10080),
        _ => { let y = m / 525600; if y <= 1 { "A year ago".into() } else { format!("{} years ago", y) } }
    }
}

/// "2026-12-01" as "1 Dec 2026"; None for anything else.
pub fn date(iso: &str) -> Option<String> {
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let mut p = iso.get(..10)?.split('-');
    let (y, m, d) = (p.next()?.parse::<u32>().ok()?, p.next()?.parse::<usize>().ok()?, p.next()?.parse::<u32>().ok()?);
    (1..=12).contains(&m).then(|| format!("{} {} {}", d, M[m - 1], y))
}

/// The brain's errors in the app's voice: what happened, then how to fix it. Unknown ones pass through.
pub fn clean_error(e: &str) -> String {
    let e = e.trim();
    let l = e.to_lowercase();
    if l.contains("can only keep png") { return "Only PNG, JPEG and WebP pictures can be added. Choose a picture in one of those formats.".into(); }
    if l.contains("too big") { return "The picture is larger than 15 MB. Choose a smaller picture.".into(); }
    if l.contains("picture is empty") { return "The file is empty. Choose another picture.".into(); }
    if l.contains("no such reference") { return "This reference no longer exists. The shelf has been refreshed.".into(); }
    if let Some(n) = e.strip_prefix("There's already a reference called ") {
        return format!("A reference named {} already exists. Choose another name.", n.trim_end_matches('.'));
    }
    if l.contains("can't reach") || l.contains("connection") { return "Can't reach the brain. Check that it is running.".into(); }
    if e.is_empty() { return "The request failed.".into(); }
    e.to_string()
}

// ---------- This computer (Instant file search) ----------

/// One file or folder the index found (`GET /api/core/find-files`), best match first.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: String,
    pub name: String,
    pub folder: bool,
    pub bytes: u64,
    /// Last changed, ms since 1970.
    pub changed: u64,
}

impl Found {
    pub fn list(v: &Value) -> Vec<Found> {
        v.get("results").and_then(Value::as_array).into_iter().flatten().filter_map(|r| {
            let path = r.get("path")?.as_str()?.to_string();
            let name = r.get("name").and_then(Value::as_str).unwrap_or(&path).to_string();
            Some(Found { name, folder: r.get("folder").and_then(Value::as_bool).unwrap_or(false), bytes: r.get("size").and_then(Value::as_u64).unwrap_or(0), changed: r.get("changed").and_then(Value::as_u64).unwrap_or(0), path })
        }).collect()
    }
    /// The folder it is in.
    pub fn folder_of(&self) -> &str {
        let cut = self.path.trim_end_matches(['/', '\\']).rfind(['/', '\\']).unwrap_or(0);
        &self.path[..cut]
    }
    /// "Folder · 3 days ago" or "18.4 MB · Yesterday".
    pub fn detail(&self, now_ms: u64) -> String {
        let what = if self.folder { "Folder".to_string() } else { size(self.bytes) };
        let when = ago(now_ms, self.changed);
        if when.is_empty() { what } else { format!("{} · {}", what, when) }
    }
    /// Whether Open may start it with its app: folders, and files that only open to be viewed (documents, pictures,
    /// audio, video, 3D, archives). Programs, scripts, shortcuts and anything else are only shown in their folder, so
    /// nothing that runs is started from here.
    pub fn can_open(&self) -> bool {
        const VIEW: &[&str] = &["txt", "md", "csv", "tsv", "json", "log", "pdf", "rtf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "epub",
            "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "heic", "svg", "psd", "kra", "xcf",
            "mp3", "wav", "ogg", "flac", "m4a", "aac", "mp4", "webm", "mov", "mkv", "avi",
            "glb", "gltf", "obj", "fbx", "stl", "blend", "zip", "7z", "rar"];
        if self.folder { return true; }
        let ext = self.name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
        VIEW.contains(&ext.as_str())
    }
}

/// Where the index stands, from the same answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IndexState {
    pub on: bool,
    pub building: bool,
    pub rows: u64,
    pub built_at: Option<u64>,
}

impl IndexState {
    pub fn from(v: &Value) -> IndexState {
        let i = &v["index"];
        IndexState { on: i["on"].as_bool().unwrap_or(false), building: i["building"].as_bool().unwrap_or(false), rows: i["rows"].as_u64().unwrap_or(0), built_at: i["builtAt"].as_u64() }
    }
    /// One line for under the search box.
    pub fn line(&self, now_ms: u64) -> String {
        let n = |x: u64| { let s = x.to_string(); let mut out = String::new(); for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { out.push(','); } out.push(c); } out };
        match (self.on, self.built_at) {
            (false, _) => "Instant file search is off. Switch it on in Settings, Tools.".into(),
            (true, None) => format!("Building the file index: {} files and folders so far.", n(self.rows)),
            (true, Some(t)) => {
                let when = ago(now_ms, t);
                format!("{} files and folders indexed, updated {}.", n(self.rows), if when == "Just now" { "just now".into() } else { when })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn made_list_reads_the_brains_answer() {
        let v = json!([
            { "type": "file", "kind": "image", "name": "harbour.png", "path": "/inn/pictures/harbour.png", "url": "/api/file?path=x", "bytes": 2_400_000, "canOpen": true, "at": 1_000_000, "tool": "painter" },
            { "kind": "audio", "name": "theme.wav", "path": "/inn/theme.wav", "bytes": 512, "at": 5.0e5, "tool": "song", "title": "Harbour theme", "sound": "music" },
            { "kind": "file", "name": "no-path" },
            { "kind": "folder", "path": "C:\\Users\\x\\Exports", "at": 0 }
        ]);
        let l = Made::list(&v);
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].display(), "harbour.png");
        assert!(l[0].can_open && l[0].has_thumb());
        assert_eq!(l[0].detail(1_000_000 + 3 * 3_600_000), "Image · 2.4 MB · 3 h ago");
        assert_eq!(l[1].display(), "Harbour theme");
        assert_eq!(l[2].name, "Exports");
        assert_eq!(l[2].detail(9), "Folder");
        assert!(!l[2].can_open);
    }

    #[test]
    fn made_filters_and_search() {
        let l = Made::list(&json!([
            { "kind": "image", "path": "/a/Red boat.png" }, { "kind": "document", "path": "/a/report.docx" },
            { "kind": "folder", "path": "/a/out" }, { "kind": "model", "path": "/a/boat.stl" }, { "kind": "audio", "path": "/a/x.wav", "title": "Sea shanty" }
        ]));
        assert_eq!(shown_made(&l, MadeKind::All, ""), vec![0, 1, 2, 3, 4]);
        assert_eq!(shown_made(&l, MadeKind::Other, ""), vec![2]);
        assert_eq!(shown_made(&l, MadeKind::All, "BOAT"), vec![0, 3]);
        assert_eq!(shown_made(&l, MadeKind::All, "red boat"), vec![0]);
        assert_eq!(shown_made(&l, MadeKind::Image, "report"), Vec::<usize>::new());
        let made = Made::list(&json!([{ "kind": "model", "path": "/3d/smooth-blend/dog.glb", "way": "blend" }, { "kind": "model", "path": "/3d/mesh/tree.glb", "way": "mesh" }, { "kind": "model", "path": "/a/part.stl" }]));
        assert_eq!([MadeKind::Model, MadeKind::Blend, MadeKind::Mesh].map(|k| shown_made(&made, k, "").len()), [3, 1, 1]);
        assert_eq!(made[0].kind_name(), "Smooth blend 3D model");
        assert_eq!(shown_made(&l, MadeKind::All, "shanty"), vec![4]);
    }

    #[test]
    fn refs_read_group_and_filter() {
        let l = Ref::list(&json!([
            { "id": "a1", "name": "Captain", "kind": "character", "file": "a1.png", "added": "2026-12-01", "width": 1024, "height": 768, "notes": "red coat" },
            { "id": "b2", "name": "Chat picture", "kind": "weird", "url": "/refs/b2.jpg" },
            { "id": "c3", "name": "Harbour", "kind": "scene", "url": "/refs/c3.webp", "added": "nonsense" },
            { "name": "no id" }
        ]));
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].url, "/refs/a1.png");
        assert_eq!(l[0].detail(), "1024 × 768 px · Added 1 Dec 2026");
        assert_eq!(l[1].kind, "chat");
        assert_eq!(l[2].detail(), "");
        let all: Vec<usize> = (0..3).collect();
        let g = grouped(&l, &all);
        assert_eq!(g.iter().map(|x| x.0).collect::<Vec<_>>(), vec!["Characters", "Scenes", "From chats"]);
        assert_eq!(shown_refs(&l, Some("scene"), ""), vec![2]);
        assert_eq!(shown_refs(&l, None, "coat"), vec![0]);
    }

    #[test]
    fn wording() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(4_200), "4.2 KB");
        assert_eq!(size(18_400_000), "18.4 MB");
        assert_eq!(size(250_000_000), "250 MB");
        assert_eq!(size(2_100_000_000), "2.1 GB");
        assert_eq!(date("2026-03-09"), Some("9 Mar 2026".into()));
        assert_eq!(date("2026-13-01"), None);
        assert_eq!(name_from_file("C:\\Pics\\captain_red-coat.final.png"), "captain red coat.final");
        assert_eq!(name_from_file("/x/.png"), ".png");
        assert!(is_picture("A.JPEG") && is_picture("b.webp") && !is_picture("c.gif"));
        assert_eq!(kind_label("model"), "3D model");
        assert_eq!(tool_label("painter"), "Image generation");
        assert_eq!(tool_label("mystery"), "");
    }

    #[test]
    fn errors_speak_as_software() {
        assert_eq!(clean_error("There's already a reference called Captain."), "A reference named Captain already exists. Choose another name.");
        assert!(clean_error("I can only keep PNG, JPEG or WebP pictures.").starts_with("Only PNG"));
        assert!(clean_error("That picture is too big (15 MB max).").contains("15 MB"));
        assert!(clean_error("Can't reach Bob's brain. Is he still running?").starts_with("Can't reach the brain"));
        for e in ["I can only keep PNG, JPEG or WebP pictures.", "That picture is too big (15 MB max).", "No such reference."] {
            let c = clean_error(e);
            assert!(!c.contains(" I ") && !c.starts_with("I ") && !c.contains("Bob"), "{c}");
        }
    }

    #[test]
    fn found_files_read_from_the_index_answer() {
        let v = serde_json::json!({ "index": { "on": true, "building": false, "rows": 123456, "builtAt": 1000 }, "results": [
            { "path": "/home/me/Documents/budget.xlsx", "name": "budget.xlsx", "folder": false, "size": 2_000_000, "changed": 1000 },
            { "path": "/home/me/Music", "name": "Music", "folder": true, "size": 0, "changed": 0 },
            { "path": "/home/me/setup.exe", "name": "setup.exe", "folder": false, "size": 10, "changed": 0 }
        ] });
        let f = Found::list(&v);
        assert_eq!(f.len(), 3);
        assert_eq!(f[0].folder_of(), "/home/me/Documents");
        assert_eq!(f[0].detail(1000 + 3 * 86_400_000), "2.0 MB · 3 days ago");
        assert_eq!(f[1].detail(5), "Folder");
        assert!(f[0].can_open() && f[1].can_open());
        assert!(!f[2].can_open(), "programs are only shown in their folder");
        let st = IndexState::from(&v);
        assert_eq!(st.line(1000), "123,456 files and folders indexed, updated just now.");
        assert_eq!(IndexState { on: true, rows: 42, ..Default::default() }.line(0), "Building the file index: 42 files and folders so far.");
        assert_eq!(IndexState::default().line(0), "Instant file search is off. Switch it on in Settings, Tools.");
    }
}
