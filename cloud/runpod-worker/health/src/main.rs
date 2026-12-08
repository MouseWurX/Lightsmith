//! lightsmith-runpod-health: RunPod's worker health check for Lamplight (see lib.rs).
//!
//! Environment (RunPod sets PORT and PORT_HEALTH on the endpoint):
//! - PORT: where Lamplight's llama-server listens (default 8080).
//! - PORT_HEALTH: where this answers RunPod (default 8081).
//! - HEALTH_CHECK_PATH: the path RunPod asks (default /ping).

use std::net::{SocketAddr, TcpListener};

fn port(name: &str, default: u16) -> u16 {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(default)
}

fn main() {
    let engine_port = port("PORT", 8080);
    let health_port = port("PORT_HEALTH", 8081);
    if engine_port == health_port {
        eprintln!("PORT and PORT_HEALTH must differ: Lamplight listens on PORT, this answers on PORT_HEALTH.");
        std::process::exit(2);
    }
    let path = std::env::var("HEALTH_CHECK_PATH").ok().filter(|p| p.starts_with('/')).unwrap_or_else(|| "/ping".into());
    let engine = SocketAddr::from(([127, 0, 0, 1], engine_port));
    let listener = match TcpListener::bind(("0.0.0.0", health_port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("Could not listen on port {health_port}: {e}");
            std::process::exit(1);
        }
    };
    lightsmith_runpod_health::serve(listener, path, engine);
}
