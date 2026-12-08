//! Downloads the pinned Cactus engine and Mirage weights, checks them, and keeps them in one folder.
//!
//! The pins are the ones Cactus's own package uses (cactus-compute 4.3.1): the engine release manifest is pinned by
//! revision and sha256, and names the sha256 of each platform's engine wheel; the weights are pinned by revision and
//! sha256. Nothing unchecked is ever written where the helper reads it.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const ENGINE_REPO: &str = "Cactus-Compute/cactus";
pub const ENGINE_VERSION: &str = "4.2.2";
pub const ENGINE_REVISION: &str = "7a7cdaecce37d83bea9060a1b8be81daba02c00c";
pub const MANIFEST_SHA256: &str = "bf121e6c66e933b0a310d39e36606509aff1e1aa4ff63aa7544683ee32b5e1a7";
pub const MIRAGE_REPO: &str = "Cactus-Compute/mirage";
pub const MIRAGE_REVISION: &str = "76c1e9e53381aca8fc3843c636216c96ff220122";
pub const MIRAGE_FILE: &str = "mirage.cact";
pub const MIRAGE_SHA256: &str = "4249a0f7515272ff76b9414bec17d7e7daf84b15b66c7fb4f17fce1e66f9f237";

const MANIFEST_MAX: u64 = 1 << 20;
const WHEEL_MAX: u64 = 256 << 20;
const LIB_MAX: usize = 256 << 20;
const WEIGHTS_MAX: u64 = 64 << 20;

/// Something that can fetch a URL, so tests can hand in files instead of the internet.
pub trait Fetch {
    fn get(&self, url: &str, max: u64) -> Result<Vec<u8>, String>;
}

/// The internet, over https. Connect time limit only: a slow download from a healthy server is not a lost one.
pub struct Net;

impl Fetch for Net {
    fn get(&self, url: &str, max: u64) -> Result<Vec<u8>, String> {
        let host = url.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or(url);
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(10))).http_status_as_error(false).build().into();
        let mut r = agent.get(url).header("user-agent", "Lightsmith").call().map_err(|e| format!("can't reach {host} ({e})"))?;
        if !r.status().is_success() {
            return Err(format!("{host} answered {}", r.status().as_u16()));
        }
        let mut buf = Vec::new();
        r.body_mut().as_reader().take(max + 1).read_to_end(&mut buf).map_err(|e| format!("the download from {host} stopped ({e})"))?;
        if buf.len() as u64 > max {
            return Err(format!("the file from {host} is bigger than expected"));
        }
        Ok(buf)
    }
}

/// The wheel tag of the engine build for this computer, or `None` where Cactus publishes none.
pub fn platform_tag() -> Option<&'static str> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some("win_amd64")
    } else if cfg!(all(windows, target_arch = "aarch64")) {
        Some("win_arm64")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("macosx_11_0_arm64")
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some("macosx_11_0_x86_64")
    } else if cfg!(all(target_os = "linux", target_env = "musl", target_arch = "x86_64")) {
        Some("musllinux_1_2_x86_64")
    } else if cfg!(all(target_os = "linux", target_env = "musl", target_arch = "aarch64")) {
        Some("musllinux_1_2_aarch64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("manylinux2014_x86_64")
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        Some("manylinux2014_aarch64")
    } else {
        None
    }
}

/// The engine library's file name for a wheel tag.
pub fn lib_name(tag: &str) -> &'static str {
    if tag.starts_with("win") {
        "libcactus.dll"
    } else if tag.starts_with("macosx") {
        "libcactus.dylib"
    } else {
        "libcactus.so"
    }
}

fn hf(repo: &str, revision: &str, path: &str) -> String {
    format!("https://huggingface.co/{repo}/resolve/{revision}/{path}")
}

pub fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// The revisions and checksums a download is checked against. [`PINNED`] in the app; tests pass their own.
#[derive(Clone, Debug)]
pub struct Pins {
    pub engine_revision: &'static str,
    pub manifest_sha256: &'static str,
    pub mirage_revision: &'static str,
    pub mirage_sha256: &'static str,
}

pub const PINNED: Pins = Pins { engine_revision: ENGINE_REVISION, manifest_sha256: MANIFEST_SHA256, mirage_revision: MIRAGE_REVISION, mirage_sha256: MIRAGE_SHA256 };

/// The two files the helper needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Files {
    pub engine: PathBuf,
    pub weights: PathBuf,
}

/// Where the files go in `dir`, for this tag.
pub fn files_in(dir: &Path, tag: &str, pins: &Pins) -> Files {
    let short = &pins.mirage_revision[..pins.mirage_revision.len().min(12)];
    Files { engine: dir.join(format!("engine-{ENGINE_VERSION}")).join(lib_name(tag)), weights: dir.join(format!("mirage-{short}.cact")) }
}

fn file_matches(path: &Path, sha: &str) -> bool {
    std::fs::read(path).map(|b| sha256_hex(&b) == sha).unwrap_or(false)
}

/// Writes through a temporary name, so a cut download never leaves a half file under the real name.
fn write_whole(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("can't make the folder {} ({e})", p.display()))?;
    }
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, data).map_err(|e| format!("can't write {} ({e})", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("can't move {} into place ({e})", path.display()))
}

/// Makes sure the pinned engine (for `tag`) and Mirage's weights are in `dir`, downloading what is missing or
/// changed. Returns their paths. `tag` is usually [`platform_tag`].
pub fn install(dir: &Path, tag: &str, net: &dyn Fetch, pins: &Pins) -> Result<Files, String> {
    let files = files_in(dir, tag, pins);

    if !file_matches(&files.weights, pins.mirage_sha256) {
        let w = net.get(&hf(MIRAGE_REPO, pins.mirage_revision, MIRAGE_FILE), WEIGHTS_MAX)?;
        if sha256_hex(&w) != pins.mirage_sha256 {
            return Err("the downloaded Mirage model does not match its checksum; nothing was saved".into());
        }
        write_whole(&files.weights, &w)?;
    }

    // The engine library's own checksum is recorded beside it once it has come out of a checked wheel.
    let stamp = files.engine.with_extension("sha256");
    let stamped = std::fs::read_to_string(&stamp).ok().map(|s| s.trim().to_string());
    if !stamped.as_deref().is_some_and(|s| file_matches(&files.engine, s)) {
        let manifest = net.get(&hf(ENGINE_REPO, pins.engine_revision, &format!("releases/{ENGINE_VERSION}/manifest.json")), MANIFEST_MAX)?;
        if sha256_hex(&manifest) != pins.manifest_sha256 {
            return Err("the vision engine's release list does not match its checksum; nothing was saved".into());
        }
        let manifest: Value = serde_json::from_slice(&manifest).map_err(|_| "the vision engine's release list is not JSON")?;
        if manifest["version"] != ENGINE_VERSION || manifest["api"] != "cactus" {
            return Err("the vision engine's release list is for another version".into());
        }
        let wheel_name = format!("python/cactus_runtime-{ENGINE_VERSION}-py3-none-{tag}.whl");
        let entry = &manifest["files"][&wheel_name];
        let (Some(size), Some(sha)) = (entry["size"].as_u64(), entry["sha256"].as_str()) else {
            return Err(format!("Cactus publishes no vision engine for this computer ({tag})"));
        };
        let wheel = net.get(&hf(ENGINE_REPO, pins.engine_revision, &format!("releases/{ENGINE_VERSION}/{wheel_name}")), WHEEL_MAX)?;
        if wheel.len() as u64 != size || sha256_hex(&wheel) != sha {
            return Err("the downloaded vision engine does not match its checksum; nothing was saved".into());
        }
        let lib = crate::zip::member(&wheel, &format!("cactus/{}", lib_name(tag)), LIB_MAX)?;
        write_whole(&files.engine, &lib)?;
        write_whole(&stamp, sha256_hex(&lib).as_bytes())?;
    }
    Ok(files)
}

/// True when both files are in place and match, without downloading anything.
pub fn installed(dir: &Path, tag: &str, pins: &Pins) -> bool {
    let f = files_in(dir, tag, pins);
    let stamp = std::fs::read_to_string(f.engine.with_extension("sha256")).unwrap_or_default();
    file_matches(&f.weights, pins.mirage_sha256) && !stamp.trim().is_empty() && file_matches(&f.engine, stamp.trim())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Files by URL, counting each request.
    struct Shelf {
        files: HashMap<String, Vec<u8>>,
        asked: RefCell<Vec<String>>,
    }

    impl Fetch for Shelf {
        fn get(&self, url: &str, max: u64) -> Result<Vec<u8>, String> {
            self.asked.borrow_mut().push(url.to_string());
            let f = self.files.get(url).cloned().ok_or(format!("no file at {url}"))?;
            if f.len() as u64 > max { Err("too big".into()) } else { Ok(f) }
        }
    }

    fn leak(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }

    fn setup(tag: &str, lib: &[u8]) -> (Shelf, Pins) {
        let wheel = crate::zip::tests::one_member_zip(&format!("cactus/{}", lib_name(tag)), lib);
        let wheel_name = format!("python/cactus_runtime-{ENGINE_VERSION}-py3-none-{tag}.whl");
        let manifest = serde_json::json!({"version": ENGINE_VERSION, "api": "cactus", "files": {wheel_name.clone(): {"size": wheel.len(), "sha256": sha256_hex(&wheel)}}}).to_string().into_bytes();
        let weights = b"mirage weights".to_vec();
        let pins = Pins { engine_revision: "e".repeat(40).leak(), manifest_sha256: leak(sha256_hex(&manifest)), mirage_revision: "m".repeat(40).leak(), mirage_sha256: leak(sha256_hex(&weights)) };
        let mut files = HashMap::new();
        files.insert(hf(ENGINE_REPO, pins.engine_revision, &format!("releases/{ENGINE_VERSION}/manifest.json")), manifest);
        files.insert(hf(ENGINE_REPO, pins.engine_revision, &format!("releases/{ENGINE_VERSION}/{wheel_name}")), wheel);
        files.insert(hf(MIRAGE_REPO, pins.mirage_revision, MIRAGE_FILE), weights);
        (Shelf { files, asked: RefCell::new(Vec::new()) }, pins)
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lightsmith-vision-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn installs_once_and_then_uses_what_is_there() {
        let dir = temp("install");
        let (shelf, pins) = setup("win_amd64", b"the engine library");
        let f = install(&dir, "win_amd64", &shelf, &pins).unwrap();
        assert_eq!(std::fs::read(&f.engine).unwrap(), b"the engine library");
        assert_eq!(std::fs::read(&f.weights).unwrap(), b"mirage weights");
        assert!(f.engine.ends_with("libcactus.dll"));
        assert!(installed(&dir, "win_amd64", &pins));
        assert_eq!(shelf.asked.borrow().len(), 3);
        install(&dir, "win_amd64", &shelf, &pins).unwrap();
        assert_eq!(shelf.asked.borrow().len(), 3, "nothing is downloaded again");
        // A changed engine file is fetched again.
        std::fs::write(&f.engine, b"tampered").unwrap();
        assert!(!installed(&dir, "win_amd64", &pins));
        install(&dir, "win_amd64", &shelf, &pins).unwrap();
        assert_eq!(std::fs::read(&f.engine).unwrap(), b"the engine library");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bad_download_saves_nothing() {
        let dir = temp("bad");
        let (mut shelf, pins) = setup("manylinux2014_x86_64", b"lib");
        shelf.files.insert(hf(MIRAGE_REPO, pins.mirage_revision, MIRAGE_FILE), b"not the weights".to_vec());
        let e = install(&dir, "manylinux2014_x86_64", &shelf, &pins).unwrap_err();
        assert!(e.contains("checksum"), "{e}");
        assert!(!files_in(&dir, "manylinux2014_x86_64", &pins).weights.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_computer_without_an_engine_build_says_so() {
        let dir = temp("none");
        let (shelf, pins) = setup("win_amd64", b"lib");
        let e = install(&dir, "manylinux2014_aarch64", &shelf, &pins).unwrap_err();
        assert!(e.contains("no vision engine for this computer"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_real_pins_are_whole() {
        assert_eq!(PINNED.engine_revision.len(), 40);
        assert_eq!(PINNED.mirage_revision.len(), 40);
        assert_eq!(PINNED.manifest_sha256.len(), 64);
        assert_eq!(PINNED.mirage_sha256.len(), 64);
        assert_eq!(lib_name("win_amd64"), "libcactus.dll");
        assert_eq!(lib_name("macosx_11_0_arm64"), "libcactus.dylib");
        assert_eq!(lib_name("manylinux2014_x86_64"), "libcactus.so");
    }
}
