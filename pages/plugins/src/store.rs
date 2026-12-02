//! Where plugins live and how they come and go: catalog download, install, update and remove.
//!
//! Installing never leaves a half-plugin behind. Every file is downloaded into a staging folder next to the plugins,
//! checked against the catalog's size and sha256, and the plugin's own plugin.json must agree with the catalog
//! (same id and version, every page and helper it names among its files). Only then is the folder moved into place
//! in one rename. An update moves the old folder aside first and puts it back if the swap fails. Removing renames the
//! folder out of sight first, so the rail never sees a plugin that is half gone, then deletes it; a file another
//! program still holds open (Windows) is cleared on the next start.
use crate::rules::{self, CatalogEntry, Found, Manifest};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The catalog the Plugins page reads unless LIGHTSMITH_PLUGIN_CATALOG names another (an https address, or a file
/// path for a catalog on this computer).
pub const DEFAULT_CATALOG: &str = "https://raw.githubusercontent.com/MouseWurX/Lightsmith/main/pages/plugins/catalog/catalog.json";

/// Lightsmith's home folder: LIGHTSMITH_HOME, else BOB_AGENT_DIR (the brain's home, as the front door uses), else
/// the system's place for app data. `env` is passed in so tests never read the real computer's.
pub fn home(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let set = |k: &str| env(k).filter(|v| !v.trim().is_empty()).map(PathBuf::from);
    if let Some(h) = set("LIGHTSMITH_HOME").or_else(|| set("BOB_AGENT_DIR")) {
        return Some(h);
    }
    if cfg!(target_os = "windows") {
        set("APPDATA").map(|d| d.join("Lightsmith"))
    } else if cfg!(target_os = "macos") {
        set("HOME").map(|d| d.join("Library/Application Support/Lightsmith"))
    } else {
        set("XDG_DATA_HOME").or_else(|| set("HOME").map(|h| h.join(".local/share"))).map(|d| d.join("lightsmith"))
    }
}

/// The catalog's address.
pub fn catalog_url(env: &dyn Fn(&str) -> Option<String>) -> String {
    env("LIGHTSMITH_PLUGIN_CATALOG").filter(|v| !v.trim().is_empty()).unwrap_or_else(|| DEFAULT_CATALOG.to_string())
}

/// Something that fetches a file by address. The real one is [`Net`]; tests pass a fake.
pub trait Fetch: Send + Sync {
    /// The whole file, refusing anything longer than `max` bytes.
    fn get(&self, url: &str, max: u64) -> Result<Vec<u8>, String>;
}

/// The internet (https) and files on this computer (file: addresses or plain paths).
pub struct Net;

impl Fetch for Net {
    fn get(&self, url: &str, max: u64) -> Result<Vec<u8>, String> {
        let mut buf = Vec::new();
        if let Some(path) = local_path(url) {
            let f = std::fs::File::open(&path).map_err(|e| format!("can't open {} ({e})", path.display()))?;
            f.take(max + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        } else {
            // Connect time limit only: a slow download from a healthy server is not a lost one.
            let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(10))).http_status_as_error(false).build().into();
            let mut r = agent.get(url).header("user-agent", "Lightsmith").call().map_err(|e| format!("can't reach {} ({e})", host(url)))?;
            if !r.status().is_success() {
                return Err(format!("{} answered {}", host(url), r.status().as_u16()));
            }
            r.body_mut().as_reader().take(max + 1).read_to_end(&mut buf).map_err(|e| format!("the download from {} stopped ({e})", host(url)))?;
        }
        if buf.len() as u64 > max {
            return Err("the file is bigger than the catalog says".into());
        }
        Ok(buf)
    }
}

fn local_path(url: &str) -> Option<PathBuf> {
    if let Some(p) = url.strip_prefix("file://") {
        // file:///C:/x on Windows, file:///home/x elsewhere
        let p = if cfg!(windows) { p.trim_start_matches('/') } else { p };
        return Some(PathBuf::from(p));
    }
    if url.contains("://") { None } else { Some(PathBuf::from(url)) }
}

fn host(url: &str) -> &str {
    url.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or(url)
}

pub fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// The largest catalog.json read.
pub const MAX_CATALOG_BYTES: u64 = 2 * 1024 * 1024;

/// Downloads and reads the catalog: the entries that can be used, and why others can't.
pub fn fetch_catalog(url: &str, f: &dyn Fetch) -> Result<(Vec<CatalogEntry>, Vec<String>), String> {
    let raw = f.get(url, MAX_CATALOG_BYTES)?;
    rules::parse_catalog(&String::from_utf8_lossy(&raw))
}

/// The plugins folder, `<home>/plugins`.
pub struct Store {
    pub dir: PathBuf,
}

impl Store {
    pub fn new(home: &Path) -> Self { Store { dir: home.join("plugins") } }

    /// Every plugin folder, read now (rules::scan skips the staging and trash folders, which start with '.').
    pub fn installed(&self) -> Vec<Found> { rules::scan(&self.dir) }

    /// The installed plugins that work, by id.
    pub fn manifests(&self) -> Vec<Manifest> {
        self.installed().into_iter().filter_map(|f| f.manifest.ok()).collect()
    }

    /// Clears what an interrupted install or remove left behind (folders starting with ".staging-", ".old-" or
    /// ".trash-"). An ".old-" folder whose plugin is missing is put back: the swap was cut off halfway.
    pub fn tidy(&self) {
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some(rest) = name.strip_prefix(".old-") {
                let id = rest.rsplit_once('-').map(|(id, _)| id).unwrap_or(rest);
                if rules::valid_id(id).is_ok() && !self.dir.join(id).exists() && std::fs::rename(e.path(), self.dir.join(id)).is_ok() {
                    continue;
                }
            }
            if name.starts_with(".staging-") || name.starts_with(".old-") || name.starts_with(".trash-") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }

    /// Installs `e`, or updates it if it is already there. Returns the new manifest.
    pub fn install(&self, e: &CatalogEntry, f: &dyn Fetch) -> Result<Manifest, String> {
        rules::valid_id(&e.id)?;
        if !e.works_here() {
            return Err(format!("{} works only on {}", e.name, e.platforms.join(", ")));
        }
        std::fs::create_dir_all(&self.dir).map_err(|err| format!("can't make the plugins folder ({err})"))?;
        let stamp = unique();
        let staging = self.dir.join(format!(".staging-{}-{stamp}", e.id));
        let result = self.stage(e, f, &staging).and_then(|m| self.swap(&e.id, &staging, &stamp).map(|_| m));
        let _ = std::fs::remove_dir_all(&staging);
        result
    }

    fn stage(&self, e: &CatalogEntry, f: &dyn Fetch, staging: &Path) -> Result<Manifest, String> {
        for file in &e.files {
            rules::valid_inner_path("file", &file.path)?;
            let bytes = f.get(&file.url, file.size)?;
            if bytes.len() as u64 != file.size {
                return Err(format!("{} came down at {} bytes, not the {} the catalog lists", file.path, bytes.len(), file.size));
            }
            if sha256_hex(&bytes) != file.sha256 {
                return Err(format!("{} doesn't match the catalog's checksum; nothing was installed", file.path));
            }
            let to = staging.join(&file.path);
            if let Some(dir) = to.parent() {
                std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
            }
            std::fs::write(&to, &bytes).map_err(|err| format!("can't write {} ({err})", file.path))?;
        }
        let raw = std::fs::read_to_string(staging.join("plugin.json")).map_err(|err| format!("plugin.json can't be read ({err})"))?;
        let m = rules::parse_manifest(&raw, &e.id)?;
        if m.version != e.version {
            return Err(format!("plugin.json says version {}, the catalog says {}", m.version, e.version));
        }
        let has = |p: &str| e.files.iter().any(|f| f.path == p);
        if let Some(p) = m.pages.iter().find(|p| !has(p)) {
            return Err(format!("page {p} is not among the plugin's files"));
        }
        if !m.entry.is_empty() && !has(&m.entry) {
            return Err(format!("helper {} is not among the plugin's files", m.entry));
        }
        if let Some(p) = m.permissions.iter().find(|p| !e.permissions.contains(p)) {
            return Err(format!("plugin.json asks for \"{p}\", which the catalog doesn't show; nothing was installed"));
        }
        Ok(m)
    }

    fn swap(&self, id: &str, staging: &Path, stamp: &str) -> Result<(), String> {
        let live = self.dir.join(id);
        let old = self.dir.join(format!(".old-{id}-{stamp}"));
        let had = live.exists();
        if had {
            std::fs::rename(&live, &old).map_err(|err| format!("the installed copy is in use; close what uses it and try again ({err})"))?;
        }
        if let Err(err) = std::fs::rename(staging, &live) {
            if had {
                let _ = std::fs::rename(&old, &live);
            }
            return Err(format!("can't move the plugin into place ({err})"));
        }
        if had {
            let _ = std::fs::remove_dir_all(&old);
        }
        Ok(())
    }

    /// Removes a plugin folder (also one whose plugin.json has a problem). Its pages leave the rail.
    pub fn remove(&self, folder: &str) -> Result<(), String> {
        if folder.is_empty() || folder.starts_with('.') || folder.contains(['/', '\\', ':']) || folder == ".." {
            return Err("that isn't a plugin folder".into());
        }
        let live = self.dir.join(folder);
        let md = std::fs::symlink_metadata(&live).map_err(|_| format!("{folder} isn't installed"))?;
        if md.file_type().is_symlink() {
            // A link: remove the link itself, never what it points at.
            return remove_link(&live).map_err(|err| format!("can't remove {folder} ({err})"));
        }
        let trash = self.dir.join(format!(".trash-{folder}-{}", unique()));
        std::fs::rename(&live, &trash).map_err(|err| format!("{folder} is in use; close what uses it and try again ({err})"))?;
        let _ = std::fs::remove_dir_all(&trash); // what's left (a file held open) goes at the next tidy
        Ok(())
    }
}

fn remove_link(p: &Path) -> std::io::Result<()> {
    std::fs::remove_file(p).or_else(|_| std::fs::remove_dir(p))
}

fn unique() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    format!("{}{t}{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}
