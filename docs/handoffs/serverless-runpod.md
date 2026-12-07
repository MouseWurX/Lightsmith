# Handoff: Big open models on RunPod serverless

Branch `claude/project-thread-bu3k2u`. Updated as the work moves. What it is and how it works:
[docs/serverless-runpod.md](../serverless-runpod.md).

## Where it stands (7 Dec 2026)

- **Built (off by default):** the brain's `serverless` route group (endpoint address, health, wake, the month's
  limit, cost line and estimate, ledger rows) and the Settings panel **Serverless cloud GPUs** (Models section:
  turn on with the privacy card, key found or missing, this month's spend, endpoints with price, Wake, Status, Use
  in chat, Remove, Add an endpoint).
- **Tests:** `brain/src/serverless.rs` (8: address, health answers, wake through starting and loading, refusals,
  the limit, no key in words, prices, the month's limit, ledger rows) and `ui/src/panels.rs` (3: add only a
  complete endpoint, privacy card before turning on, one wake at a time). All with fakes; nothing reaches RunPod. Full verify command on Linux, 7 Dec: 1050 passed, 0 failed.
- **Not built:** the chat on the endpoint. The "Add cloud brains" thread is adding `brain/src/agent/remote.rs`
  (`Remote`, `Style::Lamplight`); hook it with `serverless::current(b, &cfg)` and record use with
  `serverless::after_use`.
- **Worker (second PR):** `cloud/runpod-worker/` (owner's pick: this repository). Image with a Lamplight release,
  the health answerer (`lightsmith-runpod-health`, 4 tests), and `start.sh`. Image build not tested (no Docker
  daemon in the cloud session). Needs the Lamplight Linux CUDA release archive name (ask A8).
- **Not yet checked in the app.** No endpoint exists; nothing has been rented.

## Next steps

1. Build the worker image once Lamplight names its Linux CUDA release archive (A8).
2. Once the remote chat path lands: in the chat, wake the endpoint in the Rented brain slot before a turn (showing
   "Waking" in chat), send the turn with `Style::Lamplight`, then `after_use`.
3. With the owner's go and cost: make one Flash-Next endpoint on one H200 (about $6.99 an hour while up, about
   $7.77 a month for storage, 6 Dec prices), wake it, chat, and measure cold start and tokens a second.
4. Check what RunPod's `/ping` does on an endpoint with no worker: whether it starts one (billed) or only answers
   "no workers available". Status's wording depends on it.

## What failed or is unknown

- RunPod's load balancer wants 204 while loading; `llama-server` answers 503. Unproven whether RunPod tolerates
  503 during start-up. Ask A8 covers it.
- The estimate counts the time Lightsmith saw the worker up plus the idle timeout (5 seconds unless the endpoint's
  `idleSeconds` says otherwise). A worker kept up by someone else or by RunPod's FlashBoot is not seen.

## Code map locations

- `brain/src/MAP.md`: section "Serverless cloud GPUs".
- `ui/src/MAP.md`: row "Back up or restore, Health page, Pair a phone, Serverless cloud GPUs".
- `pages/settings/MAP.md`: row "The backup, health, phone and serverless panels".
- `cloud/runpod-worker/MAP.md`: the worker.
- Code: `brain/src/serverless.rs`; `brain/src/rent.rs` (`storagePerMonth`, `idleSeconds`, `*_pub` helpers);
  `brain/src/lib.rs` (routes, group `serverless`); `ui/src/panels.rs` (`Serverless`); `pages/settings/src/lib.rs`
  (`Panel::Serverless`, `action.serverless`, privacy header on panel calls); `ui/settings-catalog.json` and
  `pages/settings/routes.json` (`action.serverless`); `ui/src/bin/lightsmith-shot.rs` (`panel-serverless.png`).
