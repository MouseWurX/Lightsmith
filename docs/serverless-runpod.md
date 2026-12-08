# Big open models on RunPod serverless, with Lamplight

Lightsmith can chat with a big open model that runs on a RunPod serverless endpoint, with Lamplight as the server.
You pay only while a worker is up. This page says how it fits together, what it costs, and what is not built yet.
Unproven in our lab, as we have yet to test: nothing below has run on a real endpoint.

## How it works

- The endpoint is a RunPod **load balancing** serverless endpoint. Its address is `https://ENDPOINT_ID.api.runpod.ai`.
  Requests go straight to the worker's HTTP server, so Lamplight's own OpenAI-style API is used as is, under `/v1`.
  The RunPod key goes in an `Authorization: Bearer` header.
- RunPod's load balancer asks each worker's health path: 200 means ready, 204 means still loading, anything else
  means unhealthy. While no worker is up, a request may get "no workers available"; RunPod starts one.
- A worker bills from its start, through every answer, until the endpoint's idle timeout runs out after the last
  request. Storage (a network volume, or RunPod's cached model) bills by the month whether or not it runs.
- RunPod limits one request to 5.5 minutes of processing and 30 MB. Lightsmith itself sets no whole-request limit.

Sources: RunPod docs, [load balancing overview](https://docs.runpod.io/serverless/load-balancing/overview) and
[build a load balancing worker](https://docs.runpod.io/serverless/load-balancing/build-a-worker) (read 7 Dec 2026).

## In Lightsmith

Rentals go through the app's own tools, never side scripts (the owner, 7 Dec 2026).

Settings, Models, **Serverless cloud GPUs** (Lightsmith's own panel; the brain's route group `serverless`, off by
default):

- **Use RunPod serverless**: off until you turn it on; turning it on shows the privacy card (the whole chat goes to
  RunPod and the worker).
- **RunPod key**: found or missing (`RUNPOD_API_KEY`, never shown).
- **This month**: the estimated spend on rented GPUs, against the monthly limit from Online services.
- Each endpoint: model, card, endpoint ID, its price ("about $6.99 an hour while it works, plus $7.77 a month for
  storage"), and **Wake**, **Status**, **Use in chat**, **Remove**.
- **Add an endpoint**: name, endpoint ID, model, card, RunPod's serverless price an hour (required, so the cost is
  never guessed) and storage a month.
- **Make a new endpoint**: the app makes it on RunPod (REST API v2, `POST /v2/endpoints`): a load balancing endpoint
  running the worker image, no workers until asked, at most one, the pool for the card read from RunPod's GPU catalog,
  the network volume holding the model. The cost line shows before the press; making it costs nothing until a
  worker runs. Unproven in our lab, as we have yet to test: the v2 field names come from RunPod's published spec
  (read 7 Dec 2026), and the GPU catalog's shape is read defensively.
- **Hugging Face model** (in the same form): instead of a network volume, type the model as `owner/name` and,
  when it holds several quants, the file's name under Model file. After the create, the app attaches it as RunPod's
  cached model (GraphQL `saveEndpoint` with `modelReferences`, the call RunPod's console and runpodctl use; REST
  v2 has no field for it), then checks the endpoint is still a load balancer. RunPod fetches the model onto its
  hosts (`/runpod-volume/huggingface-cache/hub/models--owner--name/...`); the worker finds the file there through
  `MODEL_DIR` and `MODEL_FILE`. A private model needs the saved `HF_TOKEN`: it goes to RunPod as the endpoint's
  `HF_TOKEN` setting, and the cost line says so before the press. If the attach fails, the endpoint stays made and
  the message says what to do. Unproven in our lab, as we have yet to test: the GraphQL round trip on a load
  balancing endpoint, and how RunPod bills a cached model's storage.

Wake asks the endpoint's `/ping` until a worker answers, RunPod refuses (wrong key, no such endpoint), or the time
limit runs out (Online services' minutes limit, or 20 minutes). It refuses to start when this month's limit is
reached. The time spent goes in `rentals-ledger.json` as an estimate, so Online services adds it to the month.

The chat: **Use in chat** makes the endpoint the main brain (`models.bob` = `serverless:<id>`). On the first
request of a turn the chat says it is starting the endpoint (with its price), wakes it the same way, then sends the
turn to Lamplight there unchanged (`agent/remote.rs`, `Style::Lamplight`). Each request's time goes in the ledger
as an estimate; the wake adds the idle timeout once.

## The worker

[cloud/runpod-worker/](../cloud/runpod-worker/README.md) (kept in this repository, the owner's pick, 7 Dec 2026): an
image with a Lamplight release as published (default Lamplight 50 over llama.cpp's `server-cuda13-v1.0.0-b12359-b1b770d` image (CUDA 13)), Lightsmith's small health answerer (RunPod wants 204 while loading;
Lamplight 49 and older answer 503, so the answerer translates; Lamplight 50 answers 204 itself and the answerer stays off), and a start script (`--no-mmap`, `--no-webui`, nothing
reported). Optional grow-load (`LOAD_GROW=1`, `MODEL_URL`): Lamplight PR 69 streams the model and answers once the
shared core is in; used only once a Lamplight release has it. Ask A8 to Lamplight stays open: a 204 from Lamplight itself would make the
answerer unneeded.

## Costs found (research, 6 Dec 2026)

RunPod's flex prices on 6 Dec 2026; check the console before renting.

| Model | Licence | About 4-bit | Smallest fit | $ an hour while up | Storage $ a month |
|---|---|---|---|---|---|
| Qwen3.8-Flash-Next (6B active) | Qwen Community 1.0 | 111 GB | 1 x H200 | 6.99 | 7.77 |
| MiniMax-M3.1-Flash | minimax-community (check commercial use) | Q2 144 GB | 2 x A100 | 5.98 | 10.07 |
| DeepSeek-V4.1-Flash | MIT | Q2 335 GB | 3 x A100 | 8.97 | 23.44 |
| Hy4-preview | Apache 2.0 | STQ1 229 GB | 2 x H200 | 13.98 | 32.69 |

Best value: Flash-Next on one H200. Cold start from a volume is estimated at 1.5 to 9 minutes for it. DeepSeek V4.1
and Hy4 GGUFs need engine support Lamplight may not have yet.

## Rules

- Nothing gets rented or created on RunPod without the owner's go, with its cost.
- No key is ever read, logged or shown; it goes to curl on standard input only.
