// An engine with no marker file beside it (a copied Lamplight, as after Bob's Dec 13 folder cleanup): the launcher
// asks its --version for the build, so a model bigger than the card is fitted (--fit on) and read without mmap,
// instead of started whole on the card. Lightsmith's own (no Node counterpart). Model files are small GGUF headers in a
// temp folder removed when the test ends; nothing on the computer is read and no program is started.

use lightsmith_brain::engine::args::{build_args, exe_path, Built, Facts, Memory};
use lightsmith_brain::engine::extras::Caps;
use lightsmith_brain::engine::gguf::write_fixture;
use serde_json::json;
use std::path::{Path, PathBuf};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn start(root: &Path, gguf: &Path, version: Option<&str>, help: Option<&str>) -> Built {
    let r = root.to_string_lossy();
    let cfg = json!({
        "agentDir": format!("{r}/home"), "innDir": format!("{r}/home/inn"), "dataDir": format!("{r}/home/inn/bob"),
        "engine": "llamacpp", "gpuVramGB": 16, "models": { "bob": "q" },
        "llamacpp": { "exe": format!("{r}/home/engine/llama-server"), "port": 18080, "models": { "q": gguf.to_string_lossy() } }
    });
    let facts = Facts {
        free_ram: 24e9, container_free: f64::INFINITY, total_ram: 34359738368.0, cpus: 8, cpu_model: "Test CPU".into(),
        arm: false, platform: "linux".into(), caps: Caps::default(), help: help.map(String::from), version: version.map(String::from),
        container_limit: None, on_battery: false, template_dir: root.join("templates"),
    };
    let exe = exe_path(&cfg, "linux");
    build_args(&cfg, "q", None, false, None, 18080, &exe, &facts, &Memory::default()).unwrap()
}

fn has(b: &Built, pair: [&str; 2]) -> bool { b.args.windows(2).any(|w| w[0] == pair[0] && w[1] == pair[1]) }

#[test]
fn an_engine_with_no_marker_is_asked_its_version() {
    let d = std::env::temp_dir().join(format!("ls-engver-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let t = Temp(d.clone());
    std::fs::create_dir_all(d.join("home/engine")).unwrap();
    std::fs::create_dir_all(d.join("templates")).unwrap();
    std::fs::write(d.join("home/engine/llama-server"), "").unwrap();
    let g = d.join("brains/big.gguf");
    std::fs::create_dir_all(g.parent().unwrap()).unwrap();
    let kv = vec![
        ("general.architecture".to_string(), json!("qwen3moe")),
        ("qwen3moe.context_length".to_string(), json!(262144)),
        ("qwen3moe.block_count".to_string(), json!(48)),
        ("qwen3moe.expert_count".to_string(), json!(128)),
        ("tokenizer.chat_template".to_string(), json!("{%- for message in messages %}{{- message.content }}{%- endfor %}")),
    ];
    write_fixture(&g, &kv, &[], 1 << 20).unwrap();

    // Before: no marker and nothing asked, so build 0: no --fit, the whole model on the card.
    let old = start(&t.0, &g, None, None);
    assert!(!old.args.iter().any(|a| a == "--fit"), "{:?}", old.args);
    // Now: the engine says its build, and every build-gated flag follows.
    let new = start(&t.0, &g, Some("version: 12617 (a60927d)\nbuilt with MSVC 19.44 for x64"), None);
    assert!(has(&new, ["--fit", "on"]), "{:?}", new.args);
    assert!(new.args.iter().any(|a| a == "--cache-reuse"), "{:?}", new.args);
    // Lamplight's own wording: "version: 1.0.0-dev (build N, ...)". The 1 before the dot is not the build.
    let lamp = start(&t.0, &g, Some("version: 1.0.0-dev (build 12708, commit a60927dff)\nbuilt with MSVC 19.44 for x64"), None);
    assert!(has(&lamp, ["--fit", "on"]), "{:?}", lamp.args);
    assert!(lamp.args.iter().any(|a| a == "--load-mode"), "{:?}", lamp.args);
    // An engine that names no build but lists --fit in its help still fits.
    let by_help = start(&t.0, &g, None, Some("--fit [on|off]   fit the model to the device memory\n"));
    assert!(has(&by_help, ["--fit", "on"]), "{:?}", by_help.args);
}
