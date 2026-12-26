// Bob's own engine, Lamplight (llama-server), run from Rust: which program, the exact command line Node builds
// (args.rs, with the levers in extras.rs and the brain file's header in gguf.rs), and starting, waiting for, stopping
// and restarting it (server.rs). Lamplight itself carries over unchanged: the same flags and environment keys.
//
// This is a "cut-over" part (PORT.md): while Node runs it owns the engine, so nothing here starts one on its own.
// The status routes read what this engine holds, which is nothing until the cut-over.

pub mod apu_fit;
pub mod args;
pub mod card_server;
pub mod ears;
pub mod reader;
pub mod extras;
pub mod gguf;
pub mod hot;
pub mod js;
pub mod memory_ladder;
pub mod parts;
pub mod server;
pub mod step_fit;

use std::path::PathBuf;
use std::sync::Arc;

pub use args::{Facts, Memory, Profile};
pub use extras::{Caps, Env};
pub use server::{Engine, Loaded, Opts, Report, Setup};

/// Reads an environment key (the real process's, or a test's own).
pub type EnvFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// The brain's engines and what they need to know about the computer. A clone is the same engines: the desk, the
/// status pages and the timers all see, and stop, the one server that runs.
#[derive(Clone)]
pub struct Engines {
    pub main: Engine,
    /// The second server beside the main one (llamacpp.js besideServer), for a small brain on the processor (the
    /// Routines Hand's "Ask the brain" steps). Holds nothing until something asks it.
    pub beside: Engine,
    /// The embedding server for the knowledge library's meaning search (library_embed.rs). Holds nothing until a
    /// lookup or a vector build asks for it.
    pub embed: Engine,
    /// Environment keys the brain sees (cloud keys, PATH).
    pub env: EnvFn,
    /// process.platform: linux, win32, darwin.
    pub platform: String,
    /// Whether the computer's facts are read when a brain loads (false in tests, which pass their own).
    pub live: bool,
    /// Bob's chat templates (src/templates in Bob; shipped beside the program in Lightsmith).
    pub templates: PathBuf,
}

/// Node's process.platform for this build.
pub fn platform() -> String {
    match std::env::consts::OS {
        "windows" => "win32".into(),
        "macos" => "darwin".into(),
        o => o.into(),
    }
}

impl Default for Engines {
    fn default() -> Self {
        Engines::on(platform())
    }
}

impl Engines {
    /// The live engines for a computer that says it is `platform` (process.platform): this one's, or the recorded one a
    /// test runs on, so file names (llama-server or llama-server.exe) follow the same computer as the rest.
    pub fn on(platform: String) -> Self {
        let templates = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("templates"))).unwrap_or_default();
        let facts = Facts { free_ram: 0.0, container_free: f64::INFINITY, total_ram: 0.0, cpus: 1, cpu_model: String::new(), arm: false, platform: platform.clone(), caps: Caps::default(), help: None, version: None, container_limit: None, on_battery: false, template_dir: templates.clone() };
        Engines { main: Engine::new(Setup::new(facts.clone(), Env::new())), beside: Engine::beside(Setup::new(facts.clone(), Env::new())), embed: Engine::embed(Setup::new(facts, Env::new())), env: Arc::new(|k| std::env::var(k).ok()), platform, live: true, templates }
    }
}

impl Engines {
    /// For tests and tools: nothing is read from the computer; keys come from `env`.
    pub fn quiet(env: EnvFn, platform: &str, facts: Facts) -> Self {
        let templates = facts.template_dir.clone();
        Engines { main: Engine::new(Setup::new(facts.clone(), Env::new())), beside: Engine::beside(Setup::new(facts.clone(), Env::new())), embed: Engine::embed(Setup::new(facts, Env::new())), env, platform: platform.into(), live: false, templates }
    }

    /// Loads a brain on the main engine. With `live`, the computer's facts are read first (memory, processors, the
    /// engine's --help), as Node reads them while it builds the start.
    pub fn start(&self, cfg: &serde_json::Value, model: &str, o: &Opts) -> Result<f64, String> {
        if self.live {
            let exe = args::exe_path(cfg, &self.platform);
            let mut s = Setup::new(here(&exe, &self.platform, self.templates.clone()), std::env::vars().collect());
            s.restart_delay = std::time::Duration::from_millis(1500);
            self.main.set_setup(s);
        }
        self.main.start(cfg, model, o)
    }

    /// An engine for a test run, set up as the main one is; nothing is loaded yet. It writes only in `keep`.
    pub fn trial(&self, cfg: &serde_json::Value, keep: PathBuf) -> Engine {
        let mut s = self.main.setup();
        if self.live {
            s = Setup::new(here(&args::exe_path(cfg, &self.platform), &self.platform, self.templates.clone()), std::env::vars().collect());
            s.restart_delay = std::time::Duration::from_millis(1500);
        }
        Engine::trial(s, keep)
    }

    /// Loads a brain on the second server beside the main one (llamacpp.js chat with beside: true passes cpu: true).
    /// It goes on the graphics card when the card isn't busy and has room for it (besidePlace), else the processor.
    pub fn start_beside(&self, cfg: &serde_json::Value, model: &str, ctx: Option<u64>) -> Result<f64, String> {
        if self.live {
            let exe = args::exe_path(cfg, &self.platform);
            let mut s = Setup::new(here(&exe, &self.platform, self.templates.clone()), std::env::vars().collect());
            s.restart_delay = std::time::Duration::from_millis(1500);
            s.read_card = server::read_card_now;
            self.beside.set_setup(s);
        }
        let mut s = self.beside.setup();
        let (place, line) = server::beside_place(cfg, model, ctx, (s.read_card)());
        crate::logbook::log(cfg, "engine", &line);
        s.card = Some(place);
        self.beside.set_setup(s);
        self.beside.start(cfg, model, &Opts { ctx, cpu: true, embed: false })
    }

    /// Loads an embedding model on its own server (the knowledge library's meaning search), on the processor so it
    /// never takes the card from the brain. `model` is a GGUF file, a name from Get models, or a name in the engine's
    /// own settings. Returns its port.
    pub fn start_embed(&self, cfg: &serde_json::Value, model: &str) -> Result<u16, String> {
        let cfg = &with_file(cfg, model);
        let o = Opts { ctx: None, cpu: true, embed: true };
        if !self.embed.is_loaded(model, &o) {
            if self.live {
                let exe = args::exe_path(cfg, &self.platform);
                let mut s = Setup::new(here(&exe, &self.platform, self.templates.clone()), std::env::vars().collect());
                s.restart_delay = std::time::Duration::from_millis(1500);
                self.embed.set_setup(s);
            }
            self.embed.start(cfg, model, &o)?;
        }
        Ok(self.embed.report().port)
    }
}

/// The settings with `model`'s file in `llamacpp.models`, where the engine looks names up: as given when that already
/// names one, else the file `model` is itself, else the one Get models downloaded.
fn with_file(cfg: &serde_json::Value, model: &str) -> serde_json::Value {
    let mut cfg = cfg.clone();
    if !cfg["llamacpp"]["models"][model].is_null() {
        return cfg;
    }
    let here = std::path::Path::new(model).is_file().then(|| model.to_string());
    let got = || crate::config::catalog_file_for(cfg.as_object()?, model)?.get("gguf")?.as_str().map(str::to_string);
    let file = here.or_else(got);
    let room = cfg.is_object() && ["/llamacpp", "/llamacpp/models"].iter().all(|k| cfg.pointer(k).is_none_or(|v| v.is_object() || v.is_null()));
    if let Some(file) = file.filter(|_| room) {
        cfg["llamacpp"]["models"][model] = serde_json::Value::String(file);
    }
    cfg
}

/// The computer's facts now (what Node's os module and the engine's --help say).
pub fn here(exe: &std::path::Path, platform: &str, template_dir: PathBuf) -> Facts {
    let help = help_text(exe);
    let cg = |f: &str| std::fs::read_to_string(f).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit())).and_then(|t| t.parse::<f64>().ok());
    let container_free = if platform == "linux" {
        let (limit, used) = match cg("/sys/fs/cgroup/memory.max") {
            Some(l) => (Some(l), cg("/sys/fs/cgroup/memory.current")),
            None => (cg("/sys/fs/cgroup/memory/memory.limit_in_bytes"), cg("/sys/fs/cgroup/memory/memory.usage_in_bytes")),
        };
        match limit {
            Some(l) if l > 0.0 && l < 2f64.powi(60) => (l - used.unwrap_or(0.0)).max(0.0),
            _ => f64::INFINITY,
        }
    } else {
        f64::INFINITY
    };
    let cpu_model = std::fs::read_to_string("/proc/cpuinfo").ok().and_then(|t| t.lines().find(|l| l.starts_with("model name")).and_then(|l| l.split_once(':')).map(|(_, v)| v.trim().to_string())).unwrap_or_default();
    Facts {
        free_ram: crate::config::free_ram_now().unwrap_or(0) as f64,
        container_free,
        total_ram: crate::config::total_ram_now().unwrap_or(0) as f64,
        cpus: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
        cpu_model,
        arm: std::env::consts::ARCH.starts_with("arm") || std::env::consts::ARCH == "aarch64",
        platform: platform.into(),
        caps: args::kv_caps(exe, help.as_deref(), platform),
        help,
        version: version_text(exe),
        container_limit: None,
        on_battery: false,
        template_dir,
    }
}

/// The engine's --help, asked once with a 5 second limit; None when it isn't a llama-server or doesn't answer.
pub fn help_text(exe: &std::path::Path) -> Option<String> { ask_engine(exe, "--help") }

/// The engine's --version, asked the same way (Lamplight's copies after Bob's Dec 13 folder cleanup carry no marker
/// file, so this is how the launcher learns the build).
pub fn version_text(exe: &std::path::Path) -> Option<String> { ask_engine(exe, "--version") }

fn ask_engine(exe: &std::path::Path, flag: &str) -> Option<String> {
    let named = exe.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("llama-server"));
    if !named || !exe.exists() {
        return None;
    }
    use std::io::Read;
    let mut c = std::process::Command::new(exe).arg(flag).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().ok()?;
    // Both pipes are read while it runs, so a long help text can't fill a pipe and stall it.
    let read = |p: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut s = Vec::new();
            if let Some(mut p) = p {
                let _ = p.read_to_end(&mut s);
            }
            String::from_utf8_lossy(&s).into_owned()
        })
    };
    let out = read(c.stdout.take().map(|o| Box::new(o) as Box<dyn Read + Send>));
    let err = read(c.stderr.take().map(|e| Box::new(e) as Box<dyn Read + Send>));
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Ok(Some(_)) = c.try_wait() {
            break;
        }
        if std::time::Instant::now() > until {
            let _ = c.kill();
            let _ = c.wait();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Some(format!("{}{}", out.join().unwrap_or_default(), err.join().unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::with_file;
    use serde_json::json;

    #[test]
    fn an_embedding_model_is_found_by_file_by_name_and_by_setting() {
        let d = std::env::temp_dir().join(format!("ls-withfile-{}", std::process::id()));
        let own = d.join("models").join("bob").join("embed");
        std::fs::create_dir_all(&own).unwrap();
        let file = d.join("my-model.gguf");
        std::fs::write(&file, b"GGUF").unwrap();
        let path = file.to_string_lossy().into_owned();
        assert_eq!(with_file(&json!({}), &path)["llamacpp"]["models"][&path], json!(path));
        // Downloaded with Get models: named by its name there.
        let got = own.join("nomic-embed-text-v1.5.f16.gguf");
        std::fs::write(&got, b"GGUF").unwrap();
        let cfg = json!({ "bobModelsDir": d.join("models").join("bob"), "llamacpp": { "port": 1 } });
        let c = with_file(&cfg, "nomic-embed-text");
        assert_eq!(std::path::Path::new(c["llamacpp"]["models"]["nomic-embed-text"].as_str().unwrap()), got);
        assert_eq!(c["llamacpp"]["port"], json!(1));
        // What the settings already say stays, and an unknown name changes nothing.
        let set = json!({ "llamacpp": { "models": { "nomic-embed-text": "other.gguf" } } });
        assert_eq!(with_file(&set, "nomic-embed-text"), set);
        assert_eq!(with_file(&cfg, "no-such-model"), cfg);
        let _ = std::fs::remove_dir_all(&d);
    }
}
