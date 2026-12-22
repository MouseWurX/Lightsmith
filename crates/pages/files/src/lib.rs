//! Lightsmith's Files page: Bob's "Made by Bob" panel and his References shelf, as one page in the main window.
//!
//! - Made files: everything the assistant made or saved (`GET /api/made`), filtered by kind and searched by name,
//!   with a preview (`/api/thumb`, `/api/file`, `/api/file/peek`) and Open, Show in folder and Copy path. Opening
//!   happens on this computer through the system, for files the brain marks as safe to open.
//! - References: the pictures of characters, scenes, styles and objects the assistant paints and films from
//!   (`GET /api/refs`), with add (`POST /api/refs`, the picture's bytes), rename, change kind and notes
//!   (`POST /api/refs/update`) and remove (`POST /api/refs/delete`).
//!
//! - This computer: Instant file search over the brain's index of your folders (`GET /api/core/find-files`), fuzzy
//!   and as you type, with Open (folders and files that only open to be viewed), Show in folder and Copy path.
//!
//! The brain serves every route; this page is window work only. Pictures are fetched and decoded off the drawing
//! thread (`pics`), and every page state the tests need is public.
use lightsmith_shell::{Ctx, Page, Reply, Slot};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub mod model;
pub mod pics;
mod view;

use model::{Found, IndexState, Made, MadeKind, Ref};

/// The page's id in the window (replies come back addressed to it).
pub const ID: &str = "files";

/// The two halves of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab { Made, Refs, Computer }

/// A list's loading state.
#[derive(Clone, Debug, PartialEq)]
pub enum Load { Idle, Loading, Ready, Failed(String) }

/// The start of a text file, for the preview pane (`GET /api/file/peek`).
#[derive(Clone, Debug, PartialEq)]
pub struct Peek { pub text: String, pub cut: bool }

/// The reference being edited in the detail pane.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit { pub id: String, pub name: String, pub kind: String, pub notes: String }

/// The outcome of the last action, shown under the toolbar: good or bad, and its words.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice { pub ok: bool, pub text: String }

/// Opening files on this computer. The page never opens anything itself; tests pass a recorder.
pub trait Shell: Send + Sync {
    /// Opens the file with the app the system uses for it.
    fn open(&self, path: &Path) -> Result<(), String>;
    /// Shows the file selected in the system's file manager (or opens its folder where that isn't possible).
    fn reveal(&self, path: &Path) -> Result<(), String>;
}

/// The real system: Explorer on Windows, Finder on macOS, the desktop's file manager on Linux.
pub struct System;

impl Shell for System {
    fn open(&self, path: &Path) -> Result<(), String> {
        open::that_detached(path).map_err(|_| "The file couldn't be opened. Check that an app for this file type is installed.".to_string())
    }
    fn reveal(&self, path: &Path) -> Result<(), String> {
        let fail = |_| "The folder couldn't be opened.".to_string();
        #[cfg(windows)]
        { let mut arg = std::ffi::OsString::from("/select,"); arg.push(path); return std::process::Command::new("explorer").arg(arg).spawn().map(|_| ()).map_err(fail); }
        #[cfg(target_os = "macos")]
        { return std::process::Command::new("open").arg("-R").arg(path).spawn().map(|_| ()).map_err(fail); }
        #[cfg(not(any(windows, target_os = "macos")))]
        { open::that_detached(if path.is_dir() { path } else { path.parent().unwrap_or(path) }).map_err(fail) }
    }
}

pub struct FilesPage {
    pub tab: Tab,
    // Made files.
    pub made: Vec<Made>,
    pub made_load: Load,
    pub made_kind: MadeKind,
    pub made_search: String,
    /// The selected file, by path.
    pub made_sel: Option<String>,
    /// The preview text of the selected file, when it is text: (path, start of the file or the reason there is none).
    pub peek: Option<(String, Result<Peek, String>)>,
    // References.
    pub refs: Vec<Ref>,
    pub refs_load: Load,
    pub ref_kind: Option<&'static str>,
    pub ref_search: String,
    /// The selected reference, by id, and its fields as edited.
    pub edit: Option<Edit>,
    /// Set after Remove is pressed once: the id waiting for the second press.
    pub confirm_remove: Option<String>,
    /// Pictures picked or dropped, waiting for a kind and Add: (name, bytes).
    pub to_add: Vec<(String, Vec<u8>)>,
    pub add_kind: &'static str,
    /// Uploads and edits still waiting for the brain.
    pub busy: usize,
    add_errors: Vec<String>,
    added: usize,
    pub notice: Option<Notice>,
    pics: Option<pics::Pics>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    last_frame: Option<Instant>,
    shell: Arc<dyn Shell>,
    // This computer.
    pub find_query: String,
    /// The last query sent, and when the query last changed (asked after a short pause).
    pub find_asked: Option<String>,
    pub find_typed: Option<Instant>,
    pub found: Vec<Found>,
    pub found_load: Load,
    pub found_sel: Option<String>,
    pub index: Option<IndexState>,
}

/// The words when the index doesn't answer.
pub const NO_INDEX: &str = "The file index isn't answering. It runs in Lightsmith's own brain, which may not be running yet.";

/// How long typing must pause before the index is asked.
pub const FIND_PAUSE: std::time::Duration = std::time::Duration::from_millis(150);

/// Opens a file or folder Instant file search found: a folder, or a file that only opens to be viewed, with the
/// system's app; anything else (programs, scripts, shortcuts) is shown in its folder instead, so nothing that runs is
/// started from a search. Used by this page and by Find anything (Ctrl+K).
pub fn open_found_path(shell: &dyn Shell, path: &str, folder: bool) -> Result<(), String> {
    let f = Found { path: path.to_string(), name: Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), folder, bytes: 0, changed: 0 };
    let p = Path::new(path);
    if !p.exists() { return Err("It is no longer there. It may have been moved or deleted.".into()); }
    if f.can_open() { shell.open(p) } else { shell.reveal(p) }
}

/// The same, on this computer's own system.
pub fn open_found_here(path: &str, folder: bool) -> Result<(), String> { open_found_path(&System, path, folder) }

impl Default for FilesPage { fn default() -> Self { Self::new() } }

impl FilesPage {
    pub fn new() -> Self { Self::with_shell(Arc::new(System)) }

    pub fn with_shell(shell: Arc<dyn Shell>) -> Self {
        FilesPage {
            tab: Tab::Made, made: Vec::new(), made_load: Load::Idle, made_kind: MadeKind::All, made_search: String::new(), made_sel: None, peek: None,
            refs: Vec::new(), refs_load: Load::Idle, ref_kind: None, ref_search: String::new(), edit: None, confirm_remove: None,
            to_add: Vec::new(), add_kind: "character", busy: 0, add_errors: Vec::new(), added: 0, notice: None,
            pics: None, wake: None, last_frame: None, shell,
            find_query: String::new(), find_asked: None, find_typed: None, found: Vec::new(), found_load: Load::Idle, found_sel: None, index: None,
        }
    }

    // ---------- Reading ----------

    pub fn reload(&mut self, cx: &mut Ctx) { self.load_made(cx); self.load_refs(cx); }

    pub fn load_made(&mut self, cx: &mut Ctx) {
        if self.made_load == Load::Loading { return; }
        self.made_load = Load::Loading;
        cx.spawn(ID, "made", |b| b.get("/api/made?limit=200"));
    }

    pub fn load_refs(&mut self, cx: &mut Ctx) {
        if self.refs_load == Load::Loading { return; }
        self.refs_load = Load::Loading;
        cx.spawn(ID, "refs", |b| b.get("/api/refs"));
    }

    pub fn selected_made(&self) -> Option<&Made> { self.made_sel.as_ref().and_then(|p| self.made.iter().find(|m| &m.path == p)) }
    pub fn selected_ref(&self) -> Option<&Ref> { self.edit.as_ref().and_then(|e| self.refs.iter().find(|r| r.id == e.id)) }

    /// Selects a made file; a text file's start is read for the preview.
    pub fn select_made(&mut self, path: &str, cx: &mut Ctx) {
        self.made_sel = Some(path.to_string());
        self.notice = None;
        let Some(m) = self.selected_made() else { return };
        if m.kind == "document" && self.peek.as_ref().map(|p| p.0.as_str()) != Some(path) {
            let p = path.to_string();
            self.peek = None;
            cx.spawn(ID, format!("peek:{}", p), move |b| b.get(&format!("/api/file/peek?max=65536&path={}", pics::enc(&p))));
        }
    }

    /// Selects a reference and starts editing its fields.
    pub fn select_ref(&mut self, id: &str) {
        self.confirm_remove = None;
        self.notice = None;
        self.edit = self.refs.iter().find(|r| r.id == id).map(|r| Edit { id: r.id.clone(), name: r.name.clone(), kind: r.kind.clone(), notes: r.notes.clone() });
    }

    // ---------- Made files: actions ----------

    /// Open (with the file's own app) or show in folder. Only files the brain listed, and only openable ones.
    pub fn open_made(&mut self, reveal: bool) {
        let Some(m) = self.selected_made().cloned() else { return };
        let p = Path::new(&m.path);
        let r = if !reveal && !m.can_open {
            Err("This file type isn't opened from Lightsmith. Use Show in folder instead.".to_string())
        } else if !p.exists() {
            Err("The file is no longer there. It may have been moved or deleted.".to_string())
        } else if reveal { self.shell.reveal(p) } else { self.shell.open(p) };
        self.notice = r.err().map(|text| Notice { ok: false, text });
    }

    // ---------- This computer ----------

    /// Asks the index about what is typed, once typing has paused (and once with nothing typed, for its status line).
    pub fn find_tick(&mut self, now: Instant, cx: &mut Ctx) {
        let q = self.find_query.trim().to_string();
        if self.find_asked.as_deref() == Some(q.as_str()) { return; }
        if self.find_typed.is_some_and(|t| now.duration_since(t) < FIND_PAUSE) { return; }
        self.find_asked = Some(q.clone());
        self.found_load = Load::Loading;
        let path = format!("/api/core/find-files?limit=100&q={}", pics::enc(&q));
        cx.spawn(ID, format!("find:{}", q), move |b| b.get(&path));
    }

    /// Whether a query waits for typing to pause.
    pub fn find_pending(&self) -> bool { self.find_asked.as_deref() != Some(self.find_query.trim()) }

    pub fn selected_found(&self) -> Option<&Found> { self.found_sel.as_ref().and_then(|p| self.found.iter().find(|f| &f.path == p)) }

    /// Open or Show in folder for the selected result.
    pub fn open_found(&mut self, reveal: bool) {
        let Some(f) = self.selected_found().cloned() else { return };
        let r = if reveal {
            let p = Path::new(&f.path);
            if p.exists() { self.shell.reveal(p) } else { Err("It is no longer there. It may have been moved or deleted.".into()) }
        } else { open_found_path(self.shell.as_ref(), &f.path, f.folder) };
        self.notice = r.err().map(|text| Notice { ok: false, text });
    }

    // ---------- References: actions ----------

    /// Whether the edited fields differ from the saved reference.
    pub fn edited(&self) -> bool {
        match (self.edit.as_ref(), self.selected_ref()) {
            (Some(e), Some(r)) => e.name.trim() != r.name || e.kind != r.kind || e.notes != r.notes,
            _ => false,
        }
    }

    pub fn save_ref(&mut self, cx: &mut Ctx) {
        let Some(e) = self.edit.clone() else { return };
        if e.name.trim().is_empty() { self.notice = Some(Notice { ok: false, text: "Enter a name for the reference.".into() }); return; }
        self.busy += 1;
        let body = json!({ "id": e.id, "name": e.name.trim(), "kind": e.kind, "notes": e.notes });
        cx.spawn(ID, format!("update:{}", e.id), move |b| b.post("/api/refs/update", &body));
    }

    /// The first press asks; the second removes. The picture is deleted from the shelf, not moved to the bin.
    pub fn remove_ref(&mut self, cx: &mut Ctx) {
        let Some(id) = self.edit.as_ref().map(|e| e.id.clone()) else { return };
        if self.confirm_remove.as_deref() != Some(&id) { self.confirm_remove = Some(id); return; }
        self.confirm_remove = None;
        self.busy += 1;
        cx.spawn(ID, format!("delete:{}", id), move |b| b.post("/api/refs/delete", &json!({ "id": id })));
    }

    /// Pictures picked in the system's picker or dropped on the page: read, and held until Add.
    pub fn take_files(&mut self, files: Vec<std::path::PathBuf>) {
        let mut skipped = 0;
        for f in files {
            let name = f.to_string_lossy().to_string();
            if !model::is_picture(&name) { skipped += 1; continue; }
            match std::fs::read(&f) { Ok(b) => self.to_add.push((model::name_from_file(&name), b)), Err(_) => skipped += 1 }
        }
        self.tab = Tab::Refs;
        self.notice = (skipped > 0).then(|| Notice { ok: false, text: format!("{} {} skipped. Only PNG, JPEG and WebP pictures can be added.", skipped, if skipped == 1 { "file was" } else { "files were" }) });
    }

    /// Sends every waiting picture to the shelf under `add_kind`, each prepared on a worker first.
    pub fn add_pictures(&mut self, cx: &mut Ctx) {
        let kind = self.add_kind;
        self.added = 0;
        self.add_errors.clear();
        for (name, bytes) in std::mem::take(&mut self.to_add) {
            self.busy += 1;
            cx.spawn(ID, "add", move |b| {
                let (body, ct) = pics::prepare(&bytes).map_err(|e| format!("{}: {}", name, e))?;
                let q = format!("/api/refs?kind={}&name={}&notes=", kind, pics::enc(&name));
                pics::post_bytes(&b.base, &q, ct, &body).map_err(|e| format!("{}: {}", name, model::clean_error(&e)))
            });
        }
    }

    fn wake(&mut self, cx: &Ctx) -> Arc<dyn Fn() + Send + Sync> {
        if self.wake.is_none() {
            let w = Mutex::new(cx.waker());
            self.wake = Some(Arc::new(move || { if let Ok(w) = w.lock() { w() } }));
        }
        self.wake.clone().unwrap()
    }
}

impl Page for FilesPage {
    fn id(&self) -> &'static str { ID }
    fn title(&self) -> &'static str { "Files" }
    fn icon(&self) -> &'static str { "folder" }
    fn slot(&self) -> Slot { Slot::Main }

    fn start(&mut self, cx: &mut Ctx) {
        self.pics = Some(pics::Pics::new(&cx.brain.base));
        self.wake(cx);
        self.reload(cx);
    }

    fn on_event(&mut self, ev: &Value, cx: &mut Ctx) {
        match ev.get("type").and_then(Value::as_str).unwrap_or("") {
            // Something new was made, or the window is back after a gap.
            "made" => self.load_made(cx),
            "quick-connected" => self.reload(cx),
            _ => {}
        }
    }

    fn on_reply(&mut self, r: Reply, cx: &mut Ctx) {
        let tag = r.tag.as_str();
        match tag {
            "made" => match r.result {
                Ok(v) => {
                    self.made = Made::list(&v);
                    self.made_load = Load::Ready;
                    if self.made_sel.as_ref().is_some_and(|p| !self.made.iter().any(|m| &m.path == p)) { self.made_sel = None; }
                }
                Err(e) => self.made_load = Load::Failed(model::clean_error(&e)),
            },
            "refs" => match r.result {
                Ok(v) => {
                    self.refs = Ref::list(&v);
                    self.refs_load = Load::Ready;
                    if self.edit.as_ref().is_some_and(|e| !self.refs.iter().any(|x| x.id == e.id)) { self.edit = None; }
                }
                Err(e) => self.refs_load = Load::Failed(model::clean_error(&e)),
            },
            "add" => {
                self.busy = self.busy.saturating_sub(1);
                match r.result { Ok(_) => self.added += 1, Err(e) => self.add_errors.push(e) }
                if self.busy == 0 {
                    self.notice = Some(if self.add_errors.is_empty() {
                        Notice { ok: true, text: if self.added == 1 { "Picture added.".into() } else { format!("{} pictures added.", self.added) } }
                    } else {
                        Notice { ok: false, text: format!("{} added, {} failed. {}", self.added, self.add_errors.len(), self.add_errors.join(" ")) }
                    });
                    self.load_refs(cx);
                }
            }
            _ => {
                if let Some(q) = tag.strip_prefix("find:") {
                    if self.find_query.trim() != q { return; }
                    match r.result {
                        Ok(v) => {
                            self.found = Found::list(&v);
                            self.index = Some(IndexState::from(&v));
                            self.found_load = Load::Ready;
                            if self.found_sel.as_ref().is_some_and(|p| !self.found.iter().any(|f| &f.path == p)) { self.found_sel = None; }
                        }
                        // The window can't tell a brain that is down from one with no index route (Node alone answers
                        // 404), so the words cover both.
                        Err(_) => { self.found.clear(); self.index = None; self.found_load = Load::Failed(NO_INDEX.into()); }
                    }
                } else if let Some(path) = tag.strip_prefix("peek:") {
                    if self.made_sel.as_deref() == Some(path) {
                        let p = r.result.and_then(|v| match v.get("text").and_then(Value::as_str) {
                            Some(t) => Ok(Peek { text: t.to_string(), cut: v.get("cut").and_then(Value::as_bool).unwrap_or(false) }),
                            None => Err("No preview is available for this file.".to_string()),
                        });
                        self.peek = Some((path.to_string(), p.map_err(|_| "No preview is available for this file.".to_string())));
                    }
                } else if let Some(id) = tag.strip_prefix("update:") {
                    self.busy = self.busy.saturating_sub(1);
                    match r.result {
                        Ok(v) => {
                            if let (Some(i), Some(new)) = (self.refs.iter().position(|x| x.id == id), Ref::from(&v)) { self.refs[i] = new; }
                            self.select_ref(id);
                            self.notice = Some(Notice { ok: true, text: "Changes saved.".into() });
                        }
                        Err(e) => { self.notice = Some(Notice { ok: false, text: model::clean_error(&e) }); if e.contains("No such") { self.load_refs(cx); } }
                    }
                } else if let Some(id) = tag.strip_prefix("delete:") {
                    self.busy = self.busy.saturating_sub(1);
                    match r.result {
                        Ok(_) => {
                            let name = self.refs.iter().find(|x| x.id == id).map(|x| x.name.clone()).unwrap_or_default();
                            self.refs.retain(|x| x.id != id);
                            if self.edit.as_ref().is_some_and(|e| e.id == id) { self.edit = None; }
                            if let Some(p) = self.pics.as_mut() { p.forget(&format!("ref:{}", id)); }
                            self.notice = Some(Notice { ok: true, text: format!("{} removed.", if name.is_empty() { "Reference".into() } else { name }) });
                        }
                        Err(e) => self.notice = Some(Notice { ok: false, text: model::clean_error(&e) }),
                    }
                }
            }
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Ctx) {
        // Back on the page after time elsewhere: read both lists again (chats may have made or attached files).
        let now = Instant::now();
        if self.last_frame.is_some_and(|t| now.duration_since(t).as_secs_f32() > 1.5) { self.reload(cx); }
        self.last_frame = Some(now);
        if self.pics.is_none() { self.pics = Some(pics::Pics::new(&cx.brain.base)); }
        let wake = self.wake(cx);
        if let Some(p) = self.pics.as_mut() { p.pump(ui.ctx()); }
        // Pictures dropped anywhere on the page go to the References shelf.
        let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() { self.take_files(dropped); }
        view::show(self, ui, cx, wake);
    }
}
