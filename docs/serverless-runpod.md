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

Wake asks the endpoint's `/ping` until a worker answers, RunPod refuses (wrong key, no such endpoint), or the time
limit runs out (Online services' minutes limit, or 20 minutes). It refuses to start when this month's limit is
reached. The time spent goes in `rentals-ledger.json` as an estimate, so Online services adds it to the month.

Not built yet: the chat itself on the endpoint. The "Add cloud brains" work adds a remote chat path
(`brain/src/agent/remote.rs`, `Style::Lamplight`); `serverless::current` hands it the endpoint in the Rented brain
slot, and `serverless::after_use` records each stretch of use.

## The worker (not built here)

The worker image is Lamplight's `llama-server` and nothing else that sends data out. It needs:

- `llama-server` listening on `PORT`, with RunPod's health contract on `PORT_HEALTH`: 204 while the model loads, 200
  when ready. Today `llama-server`'s `/health` answers 503 while loading, which RunPod reads as unhealthy, so this
  needs a small change on Lamplight's side (ask A8 in [handoffs/between-projects.md](handoffs/between-projects.md)).
- The model read from RunPod's cached model (host disk, fastest) or the container disk, not memory-mapped from a
  network volume (the slowest way: 200 to 400 MB/s).
- No usage data out: nothing in the image may phone home.

Where the image lives (Lamplight's repository, or this one) is the owner's call.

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
