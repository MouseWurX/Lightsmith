//! The model behind one interface, so the helper and its tests can run a stand-in.
use crate::{Frame, Options};
use serde_json::{json, Value};

pub trait Engine {
    /// One pass over a picture. The answer is the engine's record as it gave it.
    fn describe(&mut self, frame: &Frame, options: &Options) -> Result<Value, String>;
    /// CPU threads the engine may use from now on.
    fn set_threads(&mut self, threads: usize);
}

/// A stand-in engine for tests: answers a fixed record that names the picture's size, and fails on request.
#[derive(Default)]
pub struct StandIn {
    pub threads: usize,
    pub calls: usize,
}

impl Engine for StandIn {
    fn describe(&mut self, frame: &Frame, options: &Options) -> Result<Value, String> {
        self.calls += 1;
        if options.keywords.iter().any(|k| k == "stand-in: fail") {
            return Err("the stand-in was asked to fail".into());
        }
        Ok(json!({
            "description": format!("a {}x{} test picture", frame.width, frame.height),
            "objects": [{"id": 0, "name": "panel", "bbox": [100, 100, 500, 400], "score": 0.9}],
            "text": [{"text": "SHIELDS 87%", "bbox": [120, 120, 300, 160], "score": 0.95}],
            "threads": self.threads,
        }))
    }

    fn set_threads(&mut self, threads: usize) {
        self.threads = threads;
    }
}
