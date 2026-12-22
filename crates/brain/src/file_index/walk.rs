// Walking the folders: every root listed, in parallel, into a new index. A folder whose own change time is the same as
// in the last walk keeps the rows it had (its list of names hasn't changed), so a walk after the first only lists the
// folders that changed: it still looks at every folder's change time, but not at every file.

use super::index::{Builder, Index, NONE};
use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

/// One name in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raw {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    /// Milliseconds since 1970.
    pub mtime: i64,
}

/// The file system as the index sees it. Tests pass a made-up tree.
pub trait Fs: Send + Sync {
    /// The names in a folder. Links are listed as files and never followed.
    fn list(&self, dir: &Path) -> io::Result<Vec<Raw>>;
    /// A folder's own change time (when a name in it was added, removed or renamed).
    fn dir_mtime(&self, dir: &Path) -> Option<i64>;
    /// A file or folder as it is now (None when it is gone).
    fn stat(&self, path: &Path) -> Option<Raw>;
}

fn ms(t: std::io::Result<std::time::SystemTime>) -> i64 {
    t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// This computer's file system.
pub struct RealFs;

impl Fs for RealFs {
    fn list(&self, dir: &Path) -> io::Result<Vec<Raw>> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir)?.flatten() {
            let Ok(t) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            // On Windows this comes with the listing; elsewhere it is one lstat (links are not followed).
            let md = e.metadata().ok();
            let dir = t.is_dir() && !t.is_symlink();
            out.push(Raw { name, dir, size: if dir { 0 } else { md.as_ref().map_or(0, |m| m.len()) }, mtime: md.map_or(0, |m| ms(m.modified())) });
        }
        Ok(out)
    }
    fn dir_mtime(&self, dir: &Path) -> Option<i64> {
        std::fs::symlink_metadata(dir).ok().filter(|m| m.is_dir()).map(|m| ms(m.modified()))
    }
    fn stat(&self, path: &Path) -> Option<Raw> {
        let m = std::fs::symlink_metadata(path).ok()?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Some(Raw { name, dir: m.is_dir(), size: if m.is_dir() { 0 } else { m.len() }, mtime: ms(m.modified()) })
    }
}

/// Folder names never walked into, anywhere: version control, package caches, the bins. Folders whose name starts with
/// a dot are left out too (settings and caches of programs), but files that start with a dot are kept.
const SKIP_NAMES: &[&str] = &["node_modules", "__pycache__", "$recycle.bin", "system volume information", "$windows.~bt", "$windows.~ws", "windowsapps"];
/// Folders under a root left out by default: temporary files and program caches.
const SKIP_UNDER: &[&str] = &["AppData/Local/Temp", "AppData/Local/Packages", "AppData/Local/Microsoft", "AppData/Local/Google/Chrome/User Data", "AppData/Local/Mozilla", "AppData/Roaming/Mozilla", "Library/Caches", "Library/Containers", "Library/Group Containers", "Library/Application Support/Google/Chrome"];
/// A folder holding this file marks itself as a cache (the Cache Directory Tagging convention: cargo's target, ...).
const CACHE_TAG: &str = "CACHEDIR.TAG";

/// What to walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Walk {
    pub roots: Vec<PathBuf>,
    /// Folders left out (with everything under them).
    pub skip: Vec<PathBuf>,
}

fn key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/');
    if cfg!(windows) || cfg!(target_os = "macos") {
        s.to_lowercase()
    } else {
        s.to_string()
    }
}

impl Walk {
    fn skipped(&self, path: &Path, name: &str) -> bool {
        let low = name.to_lowercase();
        if name.starts_with('.') || SKIP_NAMES.contains(&low.as_str()) {
            return true;
        }
        let k = key(path);
        self.skip.iter().any(|s| key(s) == k) || self.roots.iter().any(|r| SKIP_UNDER.iter().any(|u| key(&r.join(u)) == k))
    }
}

/// Where the walk is: rows so far (read by the status line while it runs).
#[derive(Default)]
pub struct Progress {
    pub rows: AtomicUsize,
    pub stop: AtomicBool,
}

struct Job {
    path: PathBuf,
    id: u32,
    /// The same folder's row in the last walk.
    old: Option<u32>,
}

struct Shared {
    queue: VecDeque<Job>,
    busy: usize,
}

/// Walks every root into a new index, reusing `old`'s rows for folders that haven't changed. Roots that can't be read
/// are left out. `now` stamps the result.
pub fn walk(fs: &dyn Fs, plan: &Walk, old: Option<&Index>, progress: &Progress, now: i64) -> Index {
    let kids = old.map(Index::children);
    let builder = Mutex::new(Builder::new(plan.roots.clone()));
    let shared = Mutex::new(Shared { queue: VecDeque::new(), busy: 0 });
    let wake = Condvar::new();
    {
        let mut b = builder.lock().unwrap();
        let mut sh = shared.lock().unwrap();
        for r in &plan.roots {
            if fs.dir_mtime(r).is_none() {
                continue;
            }
            // A folder's change time is set once it has been listed, so a walk cut short is never reused as complete.
            let id = b.push(NONE, &r.to_string_lossy(), true, 0, 0);
            sh.queue.push_back(Job { path: r.clone(), id, old: old.and_then(|o| o.root_id(r)) });
        }
    }
    let threads = std::thread::available_parallelism().map(|p| p.get()).unwrap_or(4).clamp(1, 8);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let job = {
                    let mut sh = shared.lock().unwrap();
                    loop {
                        if progress.stop.load(Ordering::Relaxed) {
                            sh.queue.clear();
                        }
                        if let Some(j) = sh.queue.pop_front() {
                            sh.busy += 1;
                            break Some(j);
                        }
                        if sh.busy == 0 {
                            break None;
                        }
                        sh = wake.wait(sh).unwrap();
                    }
                };
                let Some(job) = job else {
                    wake.notify_all();
                    return;
                };
                let (mtime, rows) = list_one(fs, &job, old, kids.as_deref());
                let mut next = Vec::new();
                {
                    let mut b = builder.lock().unwrap();
                    b.set_mtime(job.id, mtime);
                    let tagged = rows.iter().any(|(r, _)| !r.dir && r.name == CACHE_TAG);
                    if !tagged {
                        for (r, old_id) in rows {
                            let child = job.path.join(&r.name);
                            if r.dir && plan.skipped(&child, &r.name) {
                                continue;
                            }
                            let id = b.push(job.id, &r.name, r.dir, r.size, if r.dir { 0 } else { r.mtime });
                            if r.dir {
                                next.push(Job { path: child, id, old: old_id });
                            }
                        }
                    }
                    progress.rows.store(b.len(), Ordering::Relaxed);
                }
                let mut sh = shared.lock().unwrap();
                sh.queue.extend(next);
                sh.busy -= 1;
                wake.notify_all();
            });
        }
    });
    builder.into_inner().unwrap().finish(now)
}

/// One folder's change time and rows, each with its row in the last walk (for folders). From the last walk when the
/// folder hasn't changed since, else listed.
fn list_one(fs: &dyn Fs, job: &Job, old: Option<&Index>, kids: Option<&[Vec<u32>]>) -> (i64, Vec<(Raw, Option<u32>)>) {
    let mtime = fs.dir_mtime(&job.path).unwrap_or(0);
    if let (Some(o), Some(k), Some(oid)) = (old, kids, job.old) {
        let was = o.entry(oid);
        if was.dir && mtime != 0 && was.mtime == mtime {
            let rows = k[oid as usize]
                .iter()
                .map(|&c| {
                    let e = o.entry(c);
                    (Raw { name: o.name(c).to_string(), dir: e.dir, size: e.size, mtime: e.mtime }, e.dir.then_some(c))
                })
                .collect();
            return (mtime, rows);
        }
    }
    let Ok(listed) = fs.list(&job.path) else { return (mtime, Vec::new()) };
    let before: HashMap<&str, u32> = match (old, kids, job.old) {
        (Some(o), Some(k), Some(oid)) => k[oid as usize].iter().filter(|&&c| o.entry(c).dir).map(|&c| (o.name(c), c)).collect(),
        _ => HashMap::new(),
    };
    let rows = listed.into_iter().map(|r| {
        let was = if r.dir { before.get(r.name.as_str()).copied() } else { None };
        (r, was)
    });
    (mtime, rows.collect())
}

#[cfg(test)]
pub mod fake {
    use super::*;
    use std::collections::BTreeMap;

    /// A made-up file tree: paths with / to (folder?, size, change time). Each folder's change time is kept with it.
    #[derive(Default)]
    pub struct FakeFs {
        pub items: Mutex<BTreeMap<String, Raw>>,
        pub lists: AtomicUsize,
    }

    impl FakeFs {
        pub fn add(&self, path: &str, dir: bool, mtime: i64) {
            let name = path.rsplit('/').next().unwrap().to_string();
            self.items.lock().unwrap().insert(path.to_string(), Raw { name, dir, size: if dir { 0 } else { 100 }, mtime });
        }
        pub fn remove(&self, path: &str) {
            self.items.lock().unwrap().retain(|k, _| k != path && !k.starts_with(&format!("{path}/")));
        }
        /// Sets a folder's change time, as adding or removing a name in it does.
        pub fn touch(&self, dir: &str, mtime: i64) {
            if let Some(r) = self.items.lock().unwrap().get_mut(dir) {
                r.mtime = mtime;
            }
        }
    }

    fn s(p: &Path) -> String {
        p.to_string_lossy().replace('\\', "/")
    }

    impl Fs for FakeFs {
        fn list(&self, dir: &Path) -> io::Result<Vec<Raw>> {
            self.lists.fetch_add(1, Ordering::Relaxed);
            let d = s(dir);
            let items = self.items.lock().unwrap();
            if !items.get(&d).is_some_and(|r| r.dir) {
                return Err(io::Error::from(io::ErrorKind::NotFound));
            }
            let pre = format!("{d}/");
            Ok(items.iter().filter(|(k, _)| k.starts_with(&pre) && !k[pre.len()..].contains('/')).map(|(_, r)| r.clone()).collect())
        }
        fn dir_mtime(&self, dir: &Path) -> Option<i64> {
            self.items.lock().unwrap().get(&s(dir)).filter(|r| r.dir).map(|r| r.mtime)
        }
        fn stat(&self, path: &Path) -> Option<Raw> {
            self.items.lock().unwrap().get(&s(path)).cloned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakeFs;
    use super::*;

    fn tree() -> FakeFs {
        let f = FakeFs::default();
        f.add("/home/me", true, 1);
        f.add("/home/me/Documents", true, 1);
        f.add("/home/me/Documents/budget.xlsx", false, 1);
        f.add("/home/me/Documents/old", true, 1);
        f.add("/home/me/Documents/old/2019.txt", false, 1);
        f.add("/home/me/.config", true, 1);
        f.add("/home/me/.config/secret.ini", false, 1);
        f.add("/home/me/.bashrc", false, 1);
        f.add("/home/me/code", true, 1);
        f.add("/home/me/code/node_modules", true, 1);
        f.add("/home/me/code/node_modules/x.js", false, 1);
        f.add("/home/me/code/target", true, 1);
        f.add("/home/me/code/target/CACHEDIR.TAG", false, 1);
        f.add("/home/me/code/target/big.o", false, 1);
        f.add("/home/me/Library", true, 1);
        f.add("/home/me/Library/Caches", true, 1);
        f.add("/home/me/Library/Caches/c.bin", false, 1);
        f.add("/home/me/Private", true, 1);
        f.add("/home/me/Private/diary.md", false, 1);
        f
    }

    fn plan() -> Walk {
        Walk { roots: vec![PathBuf::from("/home/me")], skip: vec![PathBuf::from("/home/me/Private")] }
    }

    fn paths(ix: &Index) -> Vec<String> {
        let mut v: Vec<String> = (0..ix.len() as u32).map(|i| ix.path(i).to_string_lossy().replace('\\', "/")).collect();
        v.sort();
        v
    }

    #[test]
    fn walks_every_folder_but_the_left_out_ones() {
        let f = tree();
        let ix = walk(&f, &plan(), None, &Progress::default(), 5);
        assert_eq!(
            paths(&ix),
            ["/home/me", "/home/me/.bashrc", "/home/me/Documents", "/home/me/Documents/budget.xlsx", "/home/me/Documents/old", "/home/me/Documents/old/2019.txt", "/home/me/Library", "/home/me/code", "/home/me/code/target"]
        );
        assert_eq!(ix.built_at, 5);
    }

    #[test]
    fn a_second_walk_lists_only_changed_folders() {
        let f = tree();
        let first = walk(&f, &plan(), None, &Progress::default(), 5);
        let listed = f.lists.load(Ordering::Relaxed);
        // Nothing changed: nothing is listed again.
        let same = walk(&f, &plan(), Some(&first), &Progress::default(), 6);
        assert_eq!(f.lists.load(Ordering::Relaxed), listed);
        assert_eq!(paths(&same), paths(&first));
        // A file added in Documents/old changes that folder only.
        f.add("/home/me/Documents/old/2020.txt", false, 2);
        f.touch("/home/me/Documents/old", 2);
        f.remove("/home/me/Documents/budget.xlsx");
        f.touch("/home/me/Documents", 2);
        let next = walk(&f, &plan(), Some(&same), &Progress::default(), 7);
        assert_eq!(f.lists.load(Ordering::Relaxed), listed + 2);
        let p = paths(&next);
        assert!(p.contains(&"/home/me/Documents/old/2020.txt".to_string()));
        assert!(!p.contains(&"/home/me/Documents/budget.xlsx".to_string()));
        assert!(p.contains(&"/home/me/Documents/old/2019.txt".to_string()));
    }

    #[test]
    fn a_missing_root_is_left_out() {
        let f = tree();
        let p = Walk { roots: vec![PathBuf::from("/home/me/Documents"), PathBuf::from("/nope")], skip: vec![] };
        let ix = walk(&f, &p, None, &Progress::default(), 1);
        assert_eq!(paths(&ix), ["/home/me/Documents", "/home/me/Documents/budget.xlsx", "/home/me/Documents/old", "/home/me/Documents/old/2019.txt"]);
    }

    #[test]
    fn a_stop_ends_the_walk_early() {
        let f = tree();
        let pr = Progress::default();
        pr.stop.store(true, Ordering::Relaxed);
        let ix = walk(&f, &plan(), None, &pr, 1);
        assert!(ix.len() <= 1);
    }
}
