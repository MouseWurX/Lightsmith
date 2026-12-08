# Lamplight serverless worker for RunPod

A RunPod serverless worker that runs a big open model with Lamplight, for Lightsmith's **Serverless cloud GPUs**
(see [docs/serverless-runpod.md](../../docs/serverless-runpod.md)). The owner chose to keep it in this repository
(7 Dec 2026).

What is in the image:

- A **Lamplight release as published** (default Lamplight 50, `lamplight-50b12359-linux-x64.tar.gz`, which loads Qwen 4 and answers RunPod's health check itself), put over
  llama.cpp's own CUDA server image of the same base build (`server-cuda13-v1.0.0-b12359-b1b770d`; its CUDA library needs CUDA 13), as Lamplight installs over the
  official build. Checked against its SHA-256. Nothing from the engine is patched, rebuilt or copied into this
  repository. Lamplight 50 has the draft-MTP fix for Qwen 4 (patch 0300) and the health answer (0303), but no grow-load.
- **lightsmith-runpod-health** (`health/`): answers RunPod's health check on `PORT_HEALTH`. RunPod wants 204 while a
  worker starts and 200 when ready; Lamplight's `/health` answers 503 while the model loads. This asks Lamplight's
  `/health` on 127.0.0.1 and answers in RunPod's terms. It talks to nothing else.
- **Health**: patch 0303 (Lamplight 50 and later) makes `/health` answer 204 while loading when
  `LAMPLIGHT_HEALTH_LOADING=204`. The image's defaults are `PORT_HEALTH=8080` and `HEALTH_CHECK_PATH=/health`, so
  RunPod asks llama-server directly and start.sh skips the health answerer. For an image built with Lamplight 49 or
  older, set `PORT_HEALTH=8081` and `HEALTH_CHECK_PATH=/ping` (and `serverless::LAMPLIGHT_DIRECT_HEALTH` to false in
  the app): the answerer then turns llama-server's 503 into RunPod's 204.
- **start.sh**: finds the model, starts the health answerer, then `llama-server` with `--no-mmap` (read once into
  memory, not paged in over a network volume) and `--no-webui`.

Grow-load (optional, off): with `LOAD_GROW=1` and `MODEL_URL`, the worker streams the model with Lamplight's
`llama-grow-get` and answers once the shared core is in (Lamplight PR 69, draft; needs a Lamplight release that has
it). Until then the normal load path is used.

No data out: nothing in the image downloads at run time or sends usage data (`HF_HUB_OFFLINE=1`, no Hugging Face
download flags).

## Published image

`ghcr.io/mousewurx/lightsmith-lamplight-worker` (public; the owner's pick, 7 Dec 2026), built by
`.github/workflows/worker-image.yml` on each change here that reaches main, and by hand from the Actions tab. Tags:
the Lamplight release (`lamplight-50b12359`), `sha-<commit>`, `latest`. The workflow checks that no key-like
setting or key file is in the image before it publishes. Make a new endpoint fills in the Lamplight tag.

## Build

From the repository root:

    docker build -f cloud/runpod-worker/Dockerfile -t lightsmith-lamplight-worker .

Another release: `--build-arg LAMPLIGHT_TAG=lamplight-<N>b<base>` with `--build-arg
LLAMACPP_IMAGE=ghcr.io/ggml-org/llama.cpp:server-cuda13-v1.0.0-b<base>-<commit>`
(llama.cpp's tag names since v1.0.0; pick `cuda13` or `cuda12` to match what the release's `libggml-cuda.so` links); pin with `--build-arg LAMPLIGHT_SHA256=...`. The
Lamplight release must be downloadable without a sign-in for the build to fetch it.

RunPod can also build it straight from this repository (endpoint, Deploy from GitHub, Dockerfile path
`cloud/runpod-worker/Dockerfile`).

## The endpoint on RunPod

Make it by hand, only with the owner's go (it costs money):

- Serverless, New endpoint, type **Load balancing**.
- GPU: one H200 (141 GB) for Qwen3.8-Flash-Next at about 4 bits.
- Environment: `PORT=8080`, `PORT_HEALTH=8080`, `HEALTH_CHECK_PATH=/health`, `LAMPLIGHT_HEALTH_LOADING=204`, and `MODEL_PATH` (or leave it empty to use the first `.gguf` under
  `/runpod-volume`). Optional: `CONTEXT`, `GPU_LAYERS`, `LAMPLIGHT_ARGS`.
- Expose HTTP port 8080.
- Model: RunPod's cached model (fastest) or a network volume holding the GGUF.
  Lightsmith's "Make a new endpoint" sets a cached model itself (its Hugging Face model field; a private one uses
  the saved HF_TOKEN). By hand: the endpoint's Model field in RunPod's console, with `HF_TOKEN` in its environment
  for a private repo. Files land under `/runpod-volume/huggingface-cache/hub/models--<org>--<repo>/snapshots/<hash>/`;
  RunPod fetches every file in the repo, so a repo holding one quant keeps storage small. Set `MODEL_DIR` to the
  `models--...` folder and, with several quants, `MODEL_FILE` to the file's name.
- Max workers 1, active workers 0 (pay only while it works), idle timeout to taste: it is billed.

Then add it in Lightsmith: Settings, Models, Serverless cloud GPUs, Add an endpoint.

## Tested

- `cargo test -p lightsmith-runpod-health`: engine answers become RunPod's, a stand-in engine on this machine, only
  the health path answered, one request end to end.
- `sh -n start.sh`.
- Not yet tested: the image build (no Docker daemon in the cloud session) and a real worker on RunPod. Unproven in
  our lab, as we have yet to test.
