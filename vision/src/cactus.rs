//! Cactus's engine library, opened at run time. Only the helper program uses this: a crash in the engine ends the
//! helper, never the brain.
//!
//! The C functions and their arguments are the ones Cactus's own Python package binds (cactus/agent/runtime.py,
//! cactus-compute 4.3.1, engine 4.2.2): `cactus_load(bytes, len)`, `cactus_models()` (bit 4 means a Mirage model
//! is loaded), `cactus_set_threads(n)`, `cactus_last_error()`, and
//! `cactus_describe(rgb, width, height, options_json, language, keywords, out, out_len)`.
//!
//! Cactus's Python package also sends anonymous usage counts; that code is Python and does not run here.
use crate::engine::Engine;
use crate::{Frame, Options};
use serde_json::Value;
use std::ffi::{c_char, c_int, CStr, CString};
use std::path::Path;

type Load = unsafe extern "C" fn(*const u8, u64) -> c_int;
type Models = unsafe extern "C" fn() -> c_int;
type LastError = unsafe extern "C" fn() -> *const c_char;
type SetThreads = unsafe extern "C" fn(c_int);
type Describe = unsafe extern "C" fn(*const u8, c_int, c_int, *const c_char, *const c_char, *const c_char, *mut c_char, c_int) -> c_int;

/// Bit in `cactus_models()` that says a Mirage (vision) model is loaded.
pub const MIRAGE_BIT: c_int = 4;
/// Room for one record. Masks as bitmaps can be large; polygons and text are small.
const OUT_BYTES: usize = 32 * 1024 * 1024;

pub struct Cactus {
    // Kept alive for as long as the functions below are used.
    _lib: libloading::Library,
    _weights: Vec<u8>,
    last_error: LastError,
    set_threads: SetThreads,
    describe: Describe,
    out: Vec<u8>,
}

impl Cactus {
    /// Opens the engine library and loads Mirage's weights into it.
    pub fn open(engine: &Path, weights: &Path, threads: usize) -> Result<Cactus, String> {
        // Before the engine starts its own threads: they inherit the limit.
        let _ = crate::cpu::limit(threads);
        let weights_bytes = std::fs::read(weights).map_err(|e| format!("can't read the model file {} ({e})", weights.display()))?;
        // SAFETY: opening a library runs its initialisers. The file is the pinned, checksummed Cactus engine
        // (fetch.rs), and this runs in the helper process only.
        let lib = unsafe { libloading::Library::new(engine) }.map_err(|e| format!("can't open the vision engine {} ({e})", engine.display()))?;
        // SAFETY: the types match Cactus's C ABI as its own package binds it (see the module note).
        let (load, models, last_error, set_threads, describe) = unsafe {
            (
                *lib.get::<Load>(b"cactus_load\0").map_err(|e| format!("the vision engine has no cactus_load ({e})"))?,
                *lib.get::<Models>(b"cactus_models\0").map_err(|e| format!("the vision engine has no cactus_models ({e})"))?,
                *lib.get::<LastError>(b"cactus_last_error\0").map_err(|e| format!("the vision engine has no cactus_last_error ({e})"))?,
                *lib.get::<SetThreads>(b"cactus_set_threads\0").map_err(|e| format!("the vision engine has no cactus_set_threads ({e})"))?,
                *lib.get::<Describe>(b"cactus_describe\0").map_err(|e| format!("the vision engine has no cactus_describe ({e})"))?,
            )
        };
        let mut c = Cactus { _lib: lib, _weights: weights_bytes, last_error, set_threads, describe, out: vec![0; OUT_BYTES] };
        // SAFETY: pointer and length describe the weights buffer, which lives as long as `c`.
        let code = unsafe { load(c._weights.as_ptr(), c._weights.len() as u64) };
        if code < 0 {
            return Err(format!("the vision engine could not load the model ({})", c.error()));
        }
        // SAFETY: no arguments.
        if unsafe { models() } & MIRAGE_BIT == 0 {
            return Err("the model file is not a Mirage vision model".into());
        }
        c.set_threads(threads);
        Ok(c)
    }

    fn error(&self) -> String {
        // SAFETY: the engine returns a NUL-terminated string it owns, or null.
        let p = unsafe { (self.last_error)() };
        if p.is_null() {
            return "no reason given".into();
        }
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

impl Engine for Cactus {
    fn describe(&mut self, frame: &Frame, options: &Options) -> Result<Value, String> {
        let opts = CString::new(options.engine_json().to_string()).map_err(|_| "the options hold a NUL byte")?;
        let lang = options.language.as_deref().map(CString::new).transpose().map_err(|_| "the language holds a NUL byte")?;
        let keys = options.keywords_text().map(CString::new).transpose().map_err(|_| "the keywords hold a NUL byte")?;
        let ptr = |c: &Option<CString>| c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
        self.out[0] = 0;
        // SAFETY: rgb is width*height*3 bytes (Frame::new checks it); strings are NUL-terminated or null; out is
        // OUT_BYTES long and the engine is told so.
        let code = unsafe {
            (self.describe)(
                frame.rgb.as_ptr(),
                frame.width as c_int,
                frame.height as c_int,
                opts.as_ptr(),
                ptr(&lang),
                ptr(&keys),
                self.out.as_mut_ptr() as *mut c_char,
                self.out.len() as c_int,
            )
        };
        if code < 0 {
            return Err(self.error());
        }
        let end = self.out.iter().position(|b| *b == 0).unwrap_or(self.out.len());
        serde_json::from_slice(&self.out[..end]).map_err(|e| format!("the vision engine's answer was not JSON ({e})"))
    }

    fn set_threads(&mut self, threads: usize) {
        // The engine's own setting is ignored on Windows (see cpu.rs), so the process limit does the work.
        let _ = crate::cpu::limit(threads);
        // SAFETY: plain integer argument.
        unsafe { (self.set_threads)(threads.clamp(1, 256) as c_int) }
    }
}
