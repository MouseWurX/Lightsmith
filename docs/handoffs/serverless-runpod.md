# Handoff: Big open models on RunPod serverless

Branch `claude/project-thread-bu3k2u`. Updated as the work moves. What it is and how it works:
[docs/serverless-runpod.md](../serverless-runpod.md).

## Where it stands (7 Dec 2026)

- **Built (off by default):** the brain's `serverless` route group (endpoint address, health, wake, the month's
  limit, cost line and estimate, ledger rows) and the Settings panel **Serverless cloud GPUs** (Models section:
  turn on with the privacy card, key found or missing, this month's spend, endpoints with price, Wake, Status, Use
  in chat, Remove, Add an endpoint).
- **Tests:** `crates/brain/src/serverless.rs` (8: address, health answers, wake through starting and loading, refusals,
  the limit, no key in words, prices, the month's limit, ledger rows) and `crates/ui/src/panels.rs` (3: add only a
  complete endpoint, privacy card before turning on, one wake at a time). All with fakes; nothing reaches RunPod. Full verify command on Linux, 7 Dec: 1050 passed, 0 failed.
- **Make a new endpoint (third part):** POST /api/serverless/create makes it on RunPod (API v2) only on the press,
  with the cost shown first; 5 more tests. Worker start.sh has an optional grow-load path (Lamplight PR 69).
- **Hugging Face model in Make a new endpoint (Dec 8):** the form's "Hugging Face model" field (owner/name) makes
  RunPod cache it for the endpoint: REST v2 create, then GraphQL `saveEndpoint` with `modelReferences` (the
  config read back and written whole, as runpodctl's UpdateEndpointModels does), then a REST read to check the
  type stayed LOAD_BALANCER. Private models: the saved HF_TOKEN goes to RunPod in the endpoint's env. The worker
  takes `MODEL_DIR` (the cache folder) and `MODEL_FILE` (the file's name). Asked by the knowledge thread for
  the owner's Qwen 4 35B-A3B on a 48 GB card. Untested against RunPod (the cloud sandbox can't reach it).
- **Chat on an endpoint (done):** `serverless:<id>` brain ids in `agent/live.rs` (`cloud_remote`, the request
  call site): wake on the turn's first request with a starting line, then `remote::chat` with `Style::Lamplight`,
  each request's time in the ledger. "Use in chat" is POST /api/serverless/use. 1 more test.
- **Worker (second PR):** `ops/runpod-worker/` (owner's pick: this repository). Image with a Lamplight release,
  the health answerer (`lightsmith-runpod-health`, 4 tests), and `start.sh`. Image build not tested (no Docker
  daemon in the cloud session). Needs the Lamplight Linux CUDA release archive name (ask A8).
- **Not yet checked in the app.** No endpoint exists; nothing has been rented.

## Next steps

1. Worker image: published publicly to `ghcr.io/mousewurx/lightsmith-lamplight-worker` by
   `.github/workflows/worker-image.yml` (owner's go, 7 Dec). Check its first run; if GitHub made the package private,
   the owner sets it public once in the package settings. The build needs the Lamplight release downloadable without
   a sign-in.
2. Show serverless endpoints in Models (Roles) beside cloud brains, so they can be picked there too.
3. With the owner's press in the panel: make one Flash-Next endpoint on one H200 (about $6.99 an hour while up, about
   $7.77 a month for storage, 6 Dec prices), wake it, chat, and measure cold start and tokens a second.
4. Check what RunPod's `/ping` does on an endpoint with no worker: whether it starts one (billed) or only answers
   "no workers available". Status's wording depends on it.

## Health check (Dec 7)

Lamplight PR 76 (patch 0303, on lamplight-next, not in Lamplight 48 or 49): `LAMPLIGHT_HEALTH_LOADING=204` makes
`/health` answer 204 while loading. The worker always sets it. Lamplight 48 and 49 still answer 503, so endpoints keep
RunPod's check on the health answerer (8081, /ping). When the image moves to a release with 0303: set
`serverless::LAMPLIGHT_DIRECT_HEALTH` to true (RunPod then asks 8080 /health; start.sh skips the answerer).

## Worker image build (Dec 7)

The first `worker-image.yml` run failed: `ghcr.io/ggml-org/llama.cpp:server-cuda-b12359` does not exist. Since v1.0.0
llama.cpp tags its images `server-cuda13-v1.0.0-b12359-b1b770d` (also `cuda12`). Lamplight 48's and 49's `libggml-cuda.so`
links CUDA 13 (`libcudart.so.13`), so the base is the `cuda13` one. CUDA 13 needs an NVIDIA driver 580 or newer on
the RunPod host; unproven in our lab, as we have yet to test. The Lamplight release downloads without a sign-in.

## Lamplight 49 (Dec 8)

The worker image moved to Lamplight 49 (`lamplight-49b12359`), which loads Qwen 4 and has the draft-MTP fix (0300).
It does not have 0303: its binaries hold no `LAMPLIGHT_HEALTH_LOADING`, and its PATCHES list has no 0303. So
`LAMPLIGHT_DIRECT_HEALTH` stays false and RunPod keeps asking the health answerer on 8081. Same base image (CUDA 13).

## Lamplight 50 (Dec 8)

Lamplight 50 (`lamplight-50b12359`, 49 plus patch 0303) is the worker's default: its `libllama-server-impl.so` holds
`LAMPLIGHT_HEALTH_LOADING`. `serverless::LAMPLIGHT_DIRECT_HEALTH` is now true: endpoints the app makes use
`PORT_HEALTH=8080`, `HEALTH_CHECK_PATH=/health` and expose only 8080, and the image's own defaults match. Endpoints
made earlier keep 8081 and /ping, which still works (start.sh starts the answerer when PORT_HEALTH differs from PORT).
Unproven in our lab, as we have yet to test: Lamplight's 204 as RunPod reads it.

## What failed or is unknown

- The estimate counts the time Lightsmith saw the worker up plus the idle timeout (5 seconds unless the endpoint's
  `idleSeconds` says otherwise). A worker kept up by someone else or by RunPod's FlashBoot is not seen.

## Code map locations

- `crates/brain/src/MAP.md`: section "Serverless cloud GPUs".
- `crates/ui/src/MAP.md`: row "Back up or restore, Health page, Pair a phone, Serverless cloud GPUs".
- `crates/pages/settings/MAP.md`: row "The backup, health, phone and serverless panels".
- `ops/runpod-worker/MAP.md`: the worker.
- `crates/brain/src/agent/MAP.md`: Which brain row (serverless ids go through `cloud_remote`).
- Code: `crates/brain/src/serverless.rs`; `crates/brain/src/agent/live.rs` (`cloud_remote`, the request call site); `crates/brain/src/rent.rs` (`storagePerMonth`, `idleSeconds`, `*_pub` helpers);
  `crates/brain/src/lib.rs` (routes, group `serverless`); `crates/ui/src/panels.rs` (`Serverless`); `crates/pages/settings/src/lib.rs`
  (`Panel::Serverless`, `action.serverless`, privacy header on panel calls); `crates/ui/settings-catalog.json` and
  `crates/pages/settings/routes.json` (`action.serverless`); `crates/ui/src/bin/lightsmith-shot.rs` (`panel-serverless.png`).
