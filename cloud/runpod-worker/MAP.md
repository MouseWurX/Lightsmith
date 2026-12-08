# cloud/runpod-worker: code map

The Lamplight serverless worker for RunPod. How it fits: [README.md](README.md),
[docs/serverless-runpod.md](../../docs/serverless-runpod.md).

| What | Where |
|---|---|
| The image: a Lamplight release (checked by SHA-256), the health answerer, the start script | `Dockerfile` |
| Finding the model (`MODEL_PATH`, or `MODEL_FILE` / the first GGUF under `MODEL_DIR`, such as a RunPod cached model), starting the health answerer and `llama-server` | `start.sh` |
| RunPod's health check in RunPod's terms (204 loading, 200 ready, 503 broken), asked of Lamplight's `/health` | `health/src/lib.rs` (`State`, `state_of`, `ask_engine`, `reply`, `serve`); `health/src/main.rs` (ports and path from the environment) |
| Tests | `health/src/lib.rs` `tests` (a stand-in engine on 127.0.0.1) |
