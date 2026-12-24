// The model leaves memory once nothing has used it for the time set in "Free memory after ... quiet" (five minutes
// unless changed), as Bob's llamacpp.js idleTick did. The next message loads it again. Kept loaded: "Always" mode
// (except in the Coding session), a job running or waiting, a model still loading, and an engine that says it is
// answering something the desk doesn't know about (a summary, a helper).

use super::live::Desk;
use crate::status;
use serde_json::{json, Value};
use std::time::Duration;

/// How often it looks.
const EVERY: Duration = Duration::from_secs(15);

/// How long the model may stay unused, in milliseconds, or None when it is to stay loaded.
pub fn unload_after(cfg: &Value) -> Option<i64> {
    if cfg["engine"] != "llamacpp" {
        return None; // Ollama lets go by itself (keep_alive).
    }
    let big = status::current_session(cfg)["id"] == "coding";
    if status::brain_mode(cfg) == "always" && !big {
        return None;
    }
    status::keep_ms(cfg).map(|ms| ms as i64)
}

/// The engine's own word (GET /slots) on whether it is in use now: answering something, or still loading (503). No
/// answer, or an engine without the page: no.
fn answering(port: u16) -> bool {
    crate::painter_run::get_json(port, "/slots", Duration::from_secs(2)).is_some_and(|(status, v)| slots_busy(status, &v))
}

fn slots_busy(status: u16, v: &Value) -> bool {
    status == 503 || v.as_array().is_some_and(|a| a.iter().any(|s| s["is_processing"] == true))
}

/// One look. Returns the models let go.
pub fn tick(desk: &Desk, cfg: &Value) -> Vec<String> {
    let Some(ms) = unload_after(cfg) else { return vec![] };
    if desk.busy() || desk.waking() || !desk.quiet_for(ms) {
        return vec![];
    }
    let link = desk.link();
    let mut gone = Vec::new();
    if let Some((model, _)) = link.current() {
        if !answering(link.port()) && desk.quiet_for(ms) {
            link.stop();
            gone.push(model);
        }
    }
    if link.beside_current().is_some() && !answering(link.beside_port()) {
        gone.extend(link.drop_beside());
    }
    for m in &gone {
        crate::logbook::log(cfg, "engine", &format!("{m}: unloaded after {} unused", status::ms_text(ms as f64)));
    }
    if !gone.is_empty() {
        desk.broadcast(json!({ "type": "brain" }));
    }
    gone
}

pub fn start_timer(b: &crate::Brain) {
    let me = b.twin();
    let _ = std::thread::Builder::new().name("idle-unload".into()).spawn(move || loop {
        std::thread::sleep(EVERY);
        if let Some(desk) = me.agent.get() {
            tick(desk, &me.cfg());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_follows_the_setting_and_the_mode() {
        let on = |v: Value| {
            let mut c = json!({ "engine": "llamacpp" });
            c.as_object_mut().unwrap().extend(v.as_object().unwrap().clone());
            unload_after(&c)
        };
        assert_eq!(on(json!({})), Some(300_000));
        assert_eq!(on(json!({ "ollamaKeepAlive": "30s" })), Some(30_000));
        assert_eq!(on(json!({ "ollamaKeepAlive": "-1" })), None);
        assert_eq!(on(json!({ "brainMode": "always" })), None);
        assert_eq!(on(json!({ "engine": "ollama" })), None);
    }

    #[test]
    fn an_engine_that_is_answering_is_left_alone() {
        assert!(slots_busy(200, &json!([{ "id": 0, "is_processing": false }, { "id": 1, "is_processing": true }])));
        assert!(!slots_busy(200, &json!([{ "id": 0, "is_processing": false }])));
        assert!(!slots_busy(501, &json!({ "error": "not supported" })));
        assert!(slots_busy(503, &json!({ "error": "Loading model" })));
    }

    /// A link that holds a model until it is stopped.
    struct Holds(std::sync::Mutex<Option<String>>);
    impl super::super::live::Link for Holds {
        fn ensure(&self, _model: &str, _ctx: Option<u64>, _loading: &mut dyn FnMut(u64, Option<String>)) -> Result<(), String> {
            Ok(())
        }
        fn current(&self) -> Option<(String, Option<u64>)> {
            self.0.lock().unwrap().clone().map(|m| (m, Some(262144)))
        }
        fn stop(&self) {
            *self.0.lock().unwrap() = None;
        }
        fn port(&self) -> u16 {
            9
        }
        fn ctx(&self) -> u64 {
            32768
        }
        fn wait(&self) -> super::super::stream::Wait {
            Default::default()
        }
    }

    #[test]
    fn an_unused_model_leaves_memory_once_and_not_before_its_time() {
        use std::sync::atomic::{AtomicI64, Ordering};
        use std::sync::Arc;
        let clock = Arc::new(AtomicI64::new(1_000_000));
        let link = Arc::new(Holds(std::sync::Mutex::new(Some("m".into()))));
        let c = clock.clone();
        let desk = Desk::new(super::super::live::Setup {
            env: Box::new(|| super::super::unsupported("not used")),
            link: link.clone(),
            now: Box::new(move || c.load(Ordering::SeqCst)),
            zone: "UTC".into(),
            sessions: std::env::temp_dir().join(format!("ls-idle-unload-{}", std::process::id())),
        });
        let cfg = json!({ "engine": "llamacpp" });
        desk.touch();
        clock.fetch_add(299_000, Ordering::SeqCst);
        assert!(tick(&desk, &cfg).is_empty());
        // Always on keeps it, however long.
        clock.fetch_add(2_000, Ordering::SeqCst);
        assert!(tick(&desk, &json!({ "engine": "llamacpp", "brainMode": "always" })).is_empty());
        assert_eq!(tick(&desk, &cfg), ["m"]);
        assert!(super::super::live::Link::current(&*link).is_none());
        assert!(tick(&desk, &cfg).is_empty());
    }
}
