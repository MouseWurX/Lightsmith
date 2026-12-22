// The memory ladder against a real llama-server with Lamplight 0278 (cache_ram_mib) and 0201 (trim_ram). Runs only
// when LIGHTSMITH_TEST_SERVER (a llama-server) and LIGHTSMITH_TEST_BRAIN (a small .gguf) are set; skipped otherwise,
// so the computer running the tests doesn't decide anything.
use lightsmith_brain::engine::memory_ladder::{post_context, Action, Ladder, Limits, Loaded, Rung};
use serde_json::json;
use std::time::{Duration, Instant};

#[test]
fn the_ladder_talks_to_a_real_engine() {
    let (Ok(exe), Ok(brain)) = (std::env::var("LIGHTSMITH_TEST_SERVER"), std::env::var("LIGHTSMITH_TEST_BRAIN")) else {
        eprintln!("skipped: LIGHTSMITH_TEST_SERVER and LIGHTSMITH_TEST_BRAIN not set");
        return;
    };
    let port = 50411u16;
    let mut kid = std::process::Command::new(exe)
        .args(["-m", &brain, "--port", &port.to_string(), "-c", "4096", "-np", "1", "-t", "2", "--cache-ram", "2048"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("llama-server starts");
    let up = (0..300).any(|_| {
        std::thread::sleep(Duration::from_millis(200));
        std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() && post_context(port, &json!({ "cache_ram_mib": 2048 })).0
    });
    assert!(up, "the engine answers POST /context");
    let args: Vec<String> = ["-c", "4096", "--cache-ram", "2048"].iter().map(|s| s.to_string()).collect();
    let mut d = Ladder::new(Limits::for_total(32768.0), Loaded::from_args(&args, false));
    let t0 = Instant::now();
    let mut seen = Vec::new();
    for i in 0..6 {
        let now = t0 + Duration::from_secs(6 * i);
        let Some(a) = d.tick(now, 2000.0) else { continue };
        let (ok, answer) = match &a {
            Action::Engine { body, .. } => post_context(port, body),
            _ => (true, serde_json::Value::Null),
        };
        d.done(now, &a, ok);
        seen.push((a, ok, answer));
    }
    let _ = kid.kill();
    let _ = kid.wait();
    let cache: Vec<_> = seen.iter().filter(|(a, ..)| matches!(a, Action::Engine { rung: Rung::PromptCache, .. })).collect();
    assert_eq!(cache.len(), 2, "2048 -> 1024 -> 0");
    assert!(cache.iter().all(|(_, ok, ans)| *ok && ans["prompt_cache"]["limit_mib"].is_number()), "{cache:?}");
    assert_eq!(d.cache_mib, 0);
    let trim = seen.iter().find(|(a, ..)| matches!(a, Action::Engine { rung: Rung::Trim, .. })).expect("trim asked");
    assert!(trim.1 && trim.2["trim_ram"].is_object(), "{:?}", trim.2);
}
