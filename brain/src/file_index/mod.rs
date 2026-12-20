// Instant file search: a name index of the user's folders, searched fuzzily in milliseconds. Lightsmith's own (Bob had
// none); on by default (owner's rule, Dec 8: a feature that works is on; this one is local, costs nothing and sends
// nothing out). Switched off with "Instant file search" (config.json `fileSearch: false`, through /api/core/config).
//
// - The model searches it with the find_files tool (agent/run_tools.rs), and only sees what the readable folders
//   (readRoots) let it read, less secret files.
// - Find anything (Ctrl+K) and the Files page ask GET /api/core/find-files (always on in bob-core, as Node never had it).
//
// One index per computer, kept by a background thread: the first walk lists every folder; later walks, every two
// minutes, only list folders whose own change time moved (walk.rs). Saved to <dataDir>/file-index.bin so a restart
// answers at once. Turning the setting off stops the thread, drops the index and deletes the file.
//
// Whole-drive reading (the NTFS master file table and change journal, as voidtools Everything does) is not here: it
// needs administrator rights. See docs/handoffs/file-search.md.

pub mod fuzzy;
pub mod index;
pub mod store;
pub mod walk;

use crate::agent::{Built, Env};
use crate::{Brain, Call, Reply};
use index::{Found, Index, Kind, Query};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;
use walk::{Fs, Progress, RealFs, Walk};

/// The settings (config.json keys, saved through /api/core/config).
pub const KEY_ON: &str = "fileSearch";
pub const KEY_FOLDERS: &str = "fileSearchFolders";
pub const KEY_SKIP: &str = "fileSearchSkip";
/// How often the folders are looked at again.
const EVERY: Duration = Duration::from_secs(120);
/// How many rows find_files gives the model.
const TOOL_LIMIT: usize = 25;

/// What to index, from the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub walk: Walk,
    pub save_to: Option<PathBuf>,
}

fn list(cfg: &Value, key: &str) -> Vec<PathBuf> {
    cfg.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect()
}

/// Whether Instant file search is on: on unless switched off (`fileSearch: false`).
pub fn is_on(cfg: &Value) -> bool {
    cfg.get(KEY_ON) != Some(&Value::Bool(false))
}

/// The plan for these settings, None while Instant file search is off. The folders are the ones picked (the home
/// folder when none are), plus each readable folder not already inside one, so the model can find what it may read.
pub fn plan(cfg: &Value, home_dir: &Path) -> Option<Plan> {
    if !is_on(cfg) {
        return None;
    }
    let mut roots = list(cfg, KEY_FOLDERS);
    if roots.is_empty() {
        roots.push(home_dir.to_path_buf());
    }
    for r in list(cfg, "readRoots") {
        if !roots.iter().any(|x| r.starts_with(x)) {
            roots.push(r);
        }
    }
    // A picked folder inside another picked folder would be walked twice.
    let all = roots.clone();
    roots.retain(|r| !all.iter().any(|x| x != r && r.starts_with(x)));
    roots.dedup();
    let data = cfg.get("dataDir").and_then(Value::as_str).filter(|d| !d.is_empty());
    Some(Plan { walk: Walk { roots, skip: list(cfg, KEY_SKIP) }, save_to: data.map(|d| Path::new(d).join("file-index.bin")) })
}

/// Where the index stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub on: bool,
    /// A walk is running now.
    pub building: bool,
    /// Rows in the index in use (or found so far by the first walk).
    pub rows: usize,
    /// When the index in use was made; None before the first walk ends.
    pub built_at: Option<i64>,
}

struct Running {
    plan: Plan,
    progress: Arc<Progress>,
    building: Arc<AtomicBool>,
}

/// Reads the settings again, for the background thread's next round.
pub type PlanNow = Arc<dyn Fn() -> Option<Plan> + Send + Sync>;

/// The index and the thread that keeps it.
pub struct Service {
    fs: Arc<dyn Fs>,
    current: RwLock<Option<Arc<Index>>>,
    run: Mutex<Option<Running>>,
    every: Duration,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

impl Service {
    pub fn new(fs: Arc<dyn Fs>, every: Duration) -> Arc<Service> {
        Arc::new(Service { fs, current: RwLock::new(None), run: Mutex::new(None), every })
    }

    /// Starts, keeps or stops the background thread for this plan (None: off, which also drops the index and deletes
    /// its file).
    pub fn want(self: &Arc<Self>, plan: Option<Plan>, plan_now: PlanNow) {
        let mut run = self.run.lock().unwrap();
        if run.as_ref().map(|r| &r.plan) == plan.as_ref() {
            return;
        }
        if let Some(old) = run.take() {
            old.progress.stop.store(true, Ordering::Relaxed);
            if plan.is_none() {
                if let Some(f) = &old.plan.save_to {
                    let _ = std::fs::remove_file(f);
                }
            }
        }
        let Some(plan) = plan else {
            *self.current.write().unwrap() = None;
            return;
        };
        // An index of other folders is no use for these.
        if self.current.read().unwrap().as_ref().is_some_and(|c| c.roots != plan.walk.roots) {
            *self.current.write().unwrap() = None;
        }
        let progress = Arc::new(Progress::default());
        let building = Arc::new(AtomicBool::new(true));
        *run = Some(Running { plan: plan.clone(), progress: progress.clone(), building: building.clone() });
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("file-index".into()).spawn(move || me.keep(plan, progress, building, plan_now));
        if spawned.is_err() {
            *run = None;
        }
    }

    /// The background thread: load the saved index, then walk, swap in, save, wait, and again, until stopped or the
    /// settings change.
    fn keep(self: Arc<Self>, plan: Plan, progress: Arc<Progress>, building: Arc<AtomicBool>, plan_now: PlanNow) {
        if self.current.read().unwrap().is_none() {
            if let Some(saved) = plan.save_to.as_deref().and_then(store::load).filter(|s| s.roots == plan.walk.roots) {
                *self.current.write().unwrap() = Some(Arc::new(saved));
            }
        }
        loop {
            building.store(true, Ordering::Relaxed);
            let old = self.current.read().unwrap().clone();
            let ix = walk::walk(self.fs.as_ref(), &plan.walk, old.as_deref(), &progress, now_ms());
            building.store(false, Ordering::Relaxed);
            if progress.stop.load(Ordering::Relaxed) {
                return;
            }
            let ix = Arc::new(ix);
            *self.current.write().unwrap() = Some(ix.clone());
            if let Some(f) = &plan.save_to {
                let _ = store::save(&ix, f);
            }
            let mut waited = Duration::ZERO;
            while waited < self.every {
                if progress.stop.load(Ordering::Relaxed) {
                    return;
                }
                let step = Duration::from_millis(500).min(self.every - waited);
                std::thread::sleep(step);
                waited += step;
            }
            let next = plan_now();
            if next.as_ref() != Some(&plan) {
                // The settings changed: hand over (want stops this thread, and starts another when still on).
                self.want(next, plan_now);
                return;
            }
        }
    }

    pub fn status(&self) -> Status {
        let run = self.run.lock().unwrap();
        let cur = self.current.read().unwrap().clone();
        let building = run.as_ref().is_some_and(|r| r.building.load(Ordering::Relaxed));
        let rows = match (&cur, run.as_ref()) {
            (Some(c), _) => c.len(),
            (None, Some(r)) => r.progress.rows.load(Ordering::Relaxed),
            _ => 0,
        };
        Status { on: run.is_some(), building, rows, built_at: cur.map(|c| c.built_at) }
    }

    /// Searches the index in use. None before the first walk ends.
    pub fn search(&self, q: &Query, now: i64, allow: &(dyn Fn(&Path) -> bool + Sync)) -> Option<(Arc<Index>, Found)> {
        let ix = self.current.read().unwrap().clone()?;
        let found = ix.search(q, now, allow);
        Some((ix, found))
    }

    /// A row as it is on disk now (the index can be up to one round behind): None when it is gone.
    pub fn fresh(&self, path: &Path) -> Option<walk::Raw> {
        self.fs.stat(path)
    }

    /// Waits (tests) until no walk runs and an index is in use.
    #[cfg(test)]
    pub fn settle(&self) {
        for _ in 0..2000 {
            let s = self.status();
            if !s.building && s.built_at.is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the file index never finished");
    }
}

/// The one index on this computer.
pub fn shared() -> &'static Arc<Service> {
    static S: OnceLock<Arc<Service>> = OnceLock::new();
    S.get_or_init(|| Service::new(Arc::new(RealFs), EVERY))
}

fn plan_now_for(home: crate::Home, machine: crate::Machine) -> PlanNow {
    Arc::new(move || plan(&crate::config::load(&home, &machine), &machine.home_dir))
}

/// At the brain's start: starts the index when the setting is on (bob-core calls this).
pub fn start_if_on(b: &Brain) {
    let now = plan_now_for(b.home.clone(), b.machine.clone());
    if let Some(p) = now() {
        shared().want(Some(p), now);
    }
}

fn kind_of(s: Option<&str>) -> Kind {
    match s {
        Some("file") => Kind::File,
        Some("folder") => Kind::Folder,
        _ => Kind::Any,
    }
}

/// GET /api/core/find-files?q=&limit=&kind=file|folder&folder=: the best matches for Find anything and the Files page.
/// Every indexed folder counts here (it is the user's own search); the answer also says where the index stands.
pub fn get_route(b: &Brain, c: &Call) -> Reply {
    let cfg = crate::config::load(&b.home, &b.machine);
    let p = plan(&cfg, &b.machine.home_dir);
    let svc = shared();
    svc.want(p, plan_now_for(b.home.clone(), b.machine.clone()));
    Reply::ok(answer(svc, c, now_ms()))
}

fn status_json(s: &Status) -> Value {
    json!({ "on": s.on, "building": s.building, "rows": s.rows, "builtAt": s.built_at })
}

fn answer(svc: &Service, c: &Call, now: i64) -> Value {
    let st = svc.status();
    let text = c.q("q").unwrap_or("");
    let limit = c.q("limit").and_then(|l| l.parse().ok()).unwrap_or(20usize).clamp(1, 200);
    let q = Query::parse(text, kind_of(c.q("kind")), limit, c.q("folder"));
    let mut out = json!({ "index": status_json(&st), "results": [], "matched": 0, "typos": false });
    if !st.on || q.is_empty() {
        return out;
    }
    let Some((ix, found)) = svc.search(&q, now, &|_| true) else { return out };
    let rows: Vec<Value> = found
        .hits
        .iter()
        .filter_map(|h| {
            let path = ix.path(h.id);
            let now = svc.fresh(&path)?;
            Some(json!({ "path": path.to_string_lossy(), "name": ix.name(h.id), "folder": now.dir, "size": now.size, "changed": now.mtime }))
        })
        .collect();
    out["results"] = Value::Array(rows);
    out["matched"] = json!(found.matched);
    out["typos"] = json!(found.typos);
    out
}

/// The find_files tool on this computer's index (started here if it isn't running yet).
pub fn tool(env: &Env, args: &Value) -> Built<Result<String, String>> {
    let Some(m) = env.machine.as_ref() else { return crate::agent::unsupported("find_files with no computer to search") };
    let svc = shared();
    svc.want(plan(&env.cfg, Path::new(&env.home_dir)), plan_now_for(env.home.clone(), m.clone()));
    let day = |ms: i64| crate::days::ymd(&crate::days::local(m, ms));
    tool_on(svc, env, args, now_ms(), &day)
}

fn size_text(n: u64) -> String {
    const UNITS: &[&str] = &["KB", "MB", "GB", "TB"];
    if n < 1024 {
        return format!("{n} bytes");
    }
    let mut v = n as f64 / 1024.0;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if v < 10.0 {
        format!("{v:.1} {}", UNITS[u])
    } else {
        format!("{v:.0} {}", UNITS[u])
    }
}

/// find_files { name, folder?, kind? }: the best matches in the readable folders, less secret files, one per line.
pub fn tool_on(svc: &Service, env: &Env, args: &Value, now: i64, day: &dyn Fn(i64) -> String) -> Built<Result<String, String>> {
    let st = svc.status();
    if !st.on {
        return Ok(Err("Instant file search is off. It can be switched on in Settings, Tools. Use list_folder meanwhile.".into()));
    }
    let name = args.get("name").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if name.is_empty() {
        return Ok(Err("Give some words from the name, like budget 2026, or a pattern like *.blend.".into()));
    }
    let folder = match args.get("folder").and_then(Value::as_str).map(str::trim).filter(|f| !f.is_empty()) {
        Some(f) => match crate::agent::run_tools::resolve_user_path(env, f) {
            Ok(p) => Some(p.to_string_lossy().into_owned()),
            Err(e) => return Ok(Err(e)),
        },
        None => None,
    };
    let roots = crate::agent::run_tools::readable_roots(env)?;
    if roots.is_empty() {
        return Ok(Err("No folders are readable yet, so there is nothing to search. They are set in Settings, Tools, Readable folders.".into()));
    }
    let q = Query::parse(name, kind_of(args.get("kind").and_then(Value::as_str)), TOOL_LIMIT, folder.as_deref());
    let allow = |p: &Path| roots.iter().any(|r| crate::agent::run_tools::is_inside(r, p)) && !crate::agent::run_tools::is_sensitive(env, p).unwrap_or(true);
    let Some((ix, found)) = svc.search(&q, now, &allow) else {
        return Ok(Ok(format!("The file index is being built for the first time ({} files so far). Try again in a minute, or use list_folder meanwhile.", st.rows)));
    };
    let mut lines = Vec::new();
    for h in &found.hits {
        let path = ix.path(h.id);
        let Some(now) = svc.fresh(&path) else { continue };
        let what = if now.dir { "folder".to_string() } else { size_text(now.size) };
        lines.push(format!("{}  ({what}, changed {})", path.display(), day(now.mtime)));
    }
    let places: Vec<String> = roots.iter().map(|r| r.display().to_string()).collect();
    if lines.is_empty() {
        return Ok(Ok(format!("Nothing named like \"{name}\" in {}.", places.join("; "))));
    }
    let mut out = String::new();
    if found.typos {
        out.push_str("No exact spelling matched; these are close:\n");
    }
    out.push_str(&lines.join("\n"));
    if found.matched > lines.len() {
        out.push_str(&format!("\n(Up to {} more matched. Add words or a folder to narrow it.)", found.matched - lines.len()));
    }
    if st.building {
        out.push_str("\n(The index is being refreshed; a file made in the last two minutes may be missing.)");
    }
    Ok(Ok(out))
}

#[cfg(test)]
mod tests {
    use super::walk::fake::FakeFs;
    use super::*;

    fn cfg(on: bool) -> Value {
        json!({ "fileSearch": on, "readRoots": ["/home/me/Documents"], "dataDir": "" })
    }

    #[test]
    fn the_plan_follows_the_settings() {
        let home = Path::new("/home/me");
        assert_eq!(plan(&json!({ "fileSearch": false }), home), None, "off only when switched off");
        assert_eq!(plan(&json!({}), home).unwrap().walk.roots, vec![home.to_path_buf()], "on by default");
        let p = plan(&cfg(true), home).unwrap();
        assert_eq!(p.walk.roots, vec![PathBuf::from("/home/me")], "readable folders inside the home folder add nothing");
        assert_eq!(p.save_to, None);
        let p = plan(&json!({ "fileSearch": true, "fileSearchFolders": ["/data", "/data/photos"], "fileSearchSkip": ["/data/tmp"], "readRoots": ["/work"], "dataDir": "/bob/data" }), home).unwrap();
        assert_eq!(p.walk.roots, vec![PathBuf::from("/data"), PathBuf::from("/work")]);
        assert_eq!(p.walk.skip, vec![PathBuf::from("/data/tmp")]);
        assert_eq!(p.save_to, Some(PathBuf::from("/bob/data/file-index.bin")));
    }

    fn fake() -> Arc<FakeFs> {
        let f = FakeFs::default();
        f.add("/home/me", true, 1);
        f.add("/home/me/Documents", true, 1);
        f.add("/home/me/Documents/budget_2026.xlsx", false, 86_400_000 * 20_000);
        f.add("/home/me/Documents/keys.pem", false, 1);
        f.add("/home/me/Music", true, 1);
        f.add("/home/me/Music/budget song.mp3", false, 1);
        Arc::new(f)
    }

    fn env(cfg: Value) -> Env {
        Env { cfg, home: crate::Home::new(PathBuf::from("/none/config.json"), None, &json!({})), os: crate::agent::Os::Linux, home_dir: "/home/me".into(), ram_total: 0, ram_free: 0, can: Default::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None }
    }

    fn on(svc: &Arc<Service>, c: &Value) {
        let p = plan(c, Path::new("/home/me"));
        let again = p.clone();
        svc.want(p, Arc::new(move || again.clone()));
    }

    #[test]
    fn the_tool_finds_only_what_the_model_may_read() {
        let f = fake();
        let svc = Service::new(f.clone(), Duration::from_secs(3600));
        let e = env(cfg(true));
        let day = |_: i64| "2026-12-01".to_string();
        assert!(tool_on(&svc, &e, &json!({ "name": "budget" }), 0, &day).unwrap().unwrap_err().contains("off"));
        on(&svc, &e.cfg);
        svc.settle();
        let out = tool_on(&svc, &e, &json!({ "name": "budget" }), 0, &day).unwrap().unwrap();
        assert_eq!(out.replace('\\', "/"), "/home/me/Documents/budget_2026.xlsx  (100 bytes, changed 2026-12-01)", "Music isn't readable");
        // Secret files stay out even inside a readable folder.
        let out = tool_on(&svc, &e, &json!({ "name": "*.pem" }), 0, &day).unwrap().unwrap();
        assert!(out.starts_with("Nothing named like"), "{out}");
        // Typos.
        let out = tool_on(&svc, &e, &json!({ "name": "budgte" }), 0, &day).unwrap().unwrap();
        assert!(out.starts_with("No exact spelling matched") && out.contains("budget_2026.xlsx"), "{out}");
        // A file deleted since the last walk is left out.
        f.remove("/home/me/Documents/budget_2026.xlsx");
        let out = tool_on(&svc, &e, &json!({ "name": "budget" }), 0, &day).unwrap().unwrap();
        assert!(out.starts_with("Nothing named like"), "{out}");
        assert!(tool_on(&svc, &e, &json!({ "name": " " }), 0, &day).unwrap().is_err());
        // Off again: the thread stops and the index is dropped.
        svc.want(None, Arc::new(|| None));
        assert_eq!(svc.status(), Status { on: false, building: false, rows: 0, built_at: None });
    }

    #[test]
    fn the_route_answers_for_every_indexed_folder() {
        let f = fake();
        let svc = Service::new(f, Duration::from_secs(3600));
        on(&svc, &cfg(true));
        svc.settle();
        let a = answer(&svc, &Call::get("/api/core/find-files?q=budget&limit=5"), 0);
        let paths: Vec<String> = a["results"].as_array().unwrap().iter().map(|r| r["path"].as_str().unwrap().replace('\\', "/")).collect();
        assert_eq!(paths.len(), 2, "{a}");
        assert!(paths.contains(&"/home/me/Music/budget song.mp3".to_string()));
        assert_eq!(a["index"]["on"], true);
        assert_eq!(a["index"]["rows"], 6);
        let folders = answer(&svc, &Call::get("/api/core/find-files?q=mus&kind=folder"), 0);
        assert_eq!(folders["results"][0]["path"].as_str().unwrap().replace('\\', "/"), "/home/me/Music");
        assert_eq!(folders["results"][0]["folder"], true);
        svc.want(None, Arc::new(|| None));
    }

    #[test]
    fn sizes_read_plainly() {
        assert_eq!(size_text(512), "512 bytes");
        assert_eq!(size_text(2048), "2.0 KB");
        assert_eq!(size_text(50 * 1024 * 1024), "50 MB");
    }

    /// Speed on a large made-up index (one million names). Prints the time; the limit is loose so a slow test machine
    /// doesn't fail it. Run with --nocapture to see the numbers.
    #[test]
    fn a_million_names_answer_quickly() {
        use index::{Builder, NONE};
        let words = ["budget", "report", "photo", "invoice", "notes", "draft", "final", "scan", "song", "model", "house", "map", "plan", "list", "backup"];
        let exts = ["txt", "pdf", "jpg", "xlsx", "md", "blend", "mp3", "png", "docx", "zip"];
        let mut b = Builder::new(vec![PathBuf::from("/r")]);
        let root = b.push(NONE, "/r", true, 0, 0);
        let mut dirs = vec![root];
        let mut seed: u64 = 7;
        let mut rnd = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for i in 0..1_000_000u32 {
            if i % 50 == 0 {
                let p = dirs[rnd(dirs.len())];
                let d = b.push(p, &format!("{} {}", words[rnd(words.len())], i), true, 0, 0);
                dirs.push(d);
                continue;
            }
            let p = dirs[rnd(dirs.len())];
            let name = format!("{}_{}_{}.{}", words[rnd(words.len())], words[rnd(words.len())], i, exts[rnd(exts.len())]);
            b.push(p, &name, false, 1, i as i64);
        }
        let ix = b.finish(0);
        for text in ["bdgt rprt", "invoice 4242", "*.blend", "hous mdl", "reprot"] {
            let q = Query::parse(text, Kind::Any, 50, None);
            let t = std::time::Instant::now();
            let f = ix.search(&q, 0, &|_| true);
            let took = t.elapsed();
            println!("{text:>14}: {:>7} matched, typos {:5}, {:?}", f.matched, f.typos, took);
            assert!(!f.hits.is_empty(), "{text}");
            assert!(took < Duration::from_secs(5), "{text} took {took:?}");
        }
    }
}
