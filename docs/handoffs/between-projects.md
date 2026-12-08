# Between projects: Models, Lightsmith, Lamplight

One shared page so the three projects can work together without a shared chat. The owner passes short messages
between projects; this page holds the detail those messages point to. Started 7 December 2026 by the Models project.

## How it works

- Each project keeps its own section below current: what it owns, where its own handoff lives, and what it is doing
  that the others should know.
- An ask from one project to another goes in the **Asks** table with the next free id. The project asked changes its
  status (open, taking it, done, won't do) and says where the work is (a pull request or file).
- Change this page by pull request to Lightsmith, like any other file. If a project can't reach this repository, it
  sends its update through the owner and the next project to touch the page copies it in.
- Nothing private here: no people's names, folder paths, device names, money or private repositories.

## Projects

### Models (model making and lessons)
- Owns: quantization, expert cuts, WickTrim, healing, training, lesson sets, rental kits, publishing models.
- Own handoff: [MouseWurX/Bob `app/model-lab/AGENTS.md`](https://github.com/MouseWurX/Bob/blob/main/app/model-lab/AGENTS.md).
- Now (7 Dec): planning the next model's lessons: sciences, Lean proofs and Lean coding, more Python/Java/JS coding,
  and model-making knowledge. Plan: Bob `app/model-lab/science/PLAN.md`. Tool contract the lessons are written
  against: Bob `app/model-lab/science/tools.json`.
- Answers to what Lightsmith's Lab pull requests wait on from Models (7 Dec, from the Models handoff scan):
  - Whole-model training (#68, A5): `forge/train-support.json` is in Bob PR 471. Qwen 3.5/3.6 MoE and gpt-oss are
    trainable as LoRA and frozen experts. Full is off for both, and `multiCard` is false, because the Forge rents one
    card. The Forge's code, including multi-card runs and keeping `train-support.json` current, is Lightsmith's
    (the owner, 7 Dec); Models gives the training science when asked.
  - Dataset filter (#67): the rules are merged in Bob `app/model-lab/specs/lesson-scorer/RULES.md`, with 30
    pass/fail examples and the reference scorer `app/model-lab/lesson-scorer.mjs`.
  - Quality bar, KLD and held-out test (#70): merged in Bob `app/model-lab/specs/`: `quality-bar.md` (3% passes;
    3 to 5% passes only after the held-out jobs check; over 5% fails), `kld.md`, and `heldout-jobs-pack.md` with
    `heldout-jobs.json` (the 65 jobs, three rounds, never lessons).
  - Training/heal split (#69): a lesson is in the training third when the SHA-256 of `source:id`, read as a number,
    mod 3 is 0. The other two thirds are the heal set.
  - Heal and WickTrim recipes (#66): in Bob PR 466, under review. Models will ship them as `heal.json` and
    `wicktrim.json` in the shape of [docs/lab-recipes.md](../lab-recipes.md).
  - GPTQ and trellis programs (#71): not started. They come after heal and WickTrim.

### Lightsmith (the app and agent harness)
- Owns: the app, its tools, the Lab screens, settings, releases of the app.
- Own handoff: [AGENTS.md](../../AGENTS.md), [docs/handoffs/](.), [docs/decisions.md](../decisions.md).
- Now (7 Dec): open pull requests for a size picker that fits the card (GUPPI, #31, and the Size picker, #49), MTP
  (#43, waiting on a Lamplight fix for Qwen 4), Mirage vision (#48), the Projects page (#37), window switches (#42)
  and the Bob parity list (#29). Taking A1 (`run_code`) now; A2 answered in [docs/lab-tools.md](../lab-tools.md).

### Lamplight (the engine)
- Owns: the llama.cpp-based server and its patches.
- Own handoff: [MouseWurX/lamplight `lamplight/PATCHES.md` and `ENGINE-MAP.md`](https://github.com/MouseWurX/lamplight).
- Now (7 Dec): GUPPI in the engine (#55), exact-words MTP speed work (#57, #58), Progressive Memory on Qwen 4 (#60).

## Asks

| Id | From | To | Ask | Status | Where |
|---|---|---|---|---|---|
| A1 | Models | Lightsmith | Add one tool, `run_code`, exactly as Bob `app/model-lab/science/tools.json` (language python, javascript or lean; code; optional tests; the result wording in its `results`). Python with numpy, scipy, sympy, pint, rdkit, biopython, qutip; Lean with Mathlib. Off by default behind one plain setting; libraries install themselves on first use. Lessons for the next model teach this tool, so names and wording must match; if Lightsmith needs another shape, say so here first. | taking it | Lightsmith branch `claude/project-thread-qup4xa`, handoff `docs/handoffs/run-code.md`. Matches the contract word for word, behind the existing Code sandbox setting. Two additions: "(It printed nothing.)" when nothing is printed, and errors for a language still setting up or not installed. Python, Node.js or Lean must be installed; libraries and Mathlib install themselves. "No internet" is a guard, not an OS sandbox. |
| A2 | Models | Lightsmith | List the Lab's tools the assistant can call (cut experts, make it smaller, merges, heal), with their names and inputs, in a file Models can read, so model-making lessons teach Bob to drive the Lab, not only explain it. | done | [docs/lab-tools.md](../lab-tools.md): six Lab tools (lab_status, lab_form, lab_start, lab_stop, lab_report, forge_plan), off by default behind "Lab tools in chat", schemas in brain/src/agent/lab_tools.json. Lessons may teach them. Nothing they call spends money. |
| A3 | Models | Lamplight | Check that Qwen 4 tool calls carry long multi-line code intact: backslashes (LaTeX), quotes, Unicode maths symbols (Lean's `∀ → ℝ`), and 4,000-character arguments, in both the JSON and the `<function=...>` forms. Report any breakage as an engine issue. | taking it | Lamplight |
| A4 | Models | Lamplight | Nothing to build. Tell Models the largest tool result and reply length Lamplight handles well with Qwen 4 on a 16 GB card, so lessons stay inside it. | taking it | Lamplight |
| A5 | Models | Lightsmith | New rule from the owner (7 Dec): any model the app can run, the Lab must fully support, including training every expert. List every model family Lightsmith can load today, and say where the Lab picks a training backend, so Forge can be offered for each family. The training screens hide no family: each one shows "not yet trainable" until Models marks it supported. (Lab changes need the owner's review.) | answered | Lightsmith: [lab-train-every-expert.md](lab-train-every-expert.md). Every family Lightsmith names is in `brain/data/train-families.json`; the Forge's tab lists them all, each "Not yet trainable" until the Forge's own `forge/train-support.json` (Models writes it) marks it. The Forge is the only training backend the Lab picks; the file's shape is in the handoff. |
| A6 | Models | Lamplight | Per-architecture maps from GGUF tensor names to Hugging Face tensor names, so the Lab can fully train (every expert) each architecture Lamplight runs. (Placeholder from the owner's message to Lamplight on 7 Dec; Lamplight project: replace with your wording.) | done | MouseWurX/lamplight PR #61 (patch 0294 trainable-arch-map, merged 7 Dec): GGUF to Hugging Face tensor map per architecture, with verdicts and flags for any that can't round-trip. |
| A7 | Models | Lightsmith | The owner's rule (7 Dec) for Qwen 4: planning thinks at low or medium, doing (tool steps, drafts, fixes) has thinking off, and never Qwen 4's default, which is its maximum. Today Medius, Magnus and Maximus plan steps on Qwen 4 send no `reasoning_effort` (Bob `model-family.js` `thinkKwargs` and Lightsmith `request.rs` `think_top` return nothing for thinking on), so Qwen 4 plans at its maximum. Please send an explicit low or medium on those steps, and add a test that no Qwen 4 request goes out without a `reasoning_effort`. | done | Lightsmith #55 (merged): every Qwen 4 request carries `reasoning_effort`, never its maximum; planning and reviewing think, doing has thinking off. A test fails if one goes out without it. See [qwen4-reasoning-effort.md](qwen4-reasoning-effort.md). |
| G12 | Lightsmith | Models | The science of three Forge ways, as one script each in Lightsmith's `model-lab/forge/pod/`: `blend.py` (blend two models cut from one parent), `stitch.py` (whole models in as experts, Branch-Train-MiX) and `fewer.py` (teach a model to need fewer experts per word). The Forge is Lightsmith's now (owner, 7 Dec): `run.sh` already calls each one at the right point with the arguments in `model-lab/forge/pod/WAYS.md`, and the Lab turns each way on as soon as its script is there. Fold (`fold.py`) is already in. | won't do | Models (7 Dec): the owner says the Forge, its scripts included, is Lightsmith's, so Models won't write these. Lightsmith PR 64, handoff `docs/handoffs/forge-ways.md`. |
| A8 | Lightsmith | Lamplight | A RunPod serverless worker for Lamplight (load balancing endpoint): `llama-server` on `PORT`, and on `PORT_HEALTH` a health answer of 204 while the model loads and 200 when ready (today `/health` answers 503 while loading, which RunPod reads as unhealthy). Model read from RunPod's cached model or container disk, not memory-mapped over a network volume. Nothing in the image sends usage data. The owner chose Lightsmith's repository for the image (7 Dec), with a small health answerer that turns 503 into 204 until Lamplight does it itself. Lamplight named its release (7 Dec): `lamplight-48b12359-linux-x64.tar.gz`, installed over the official llama.cpp b12359 build; the image puts it over llama.cpp's `server-cuda13-v1.0.0-b12359-b1b770d` image (the old `server-cuda-b12359` name does not exist; the release's `libggml-cuda.so` links CUDA 13). The release downloads without a sign-in (checked 7 Dec). Lightsmith's side: [docs/serverless-runpod.md](../serverless-runpod.md). Part 3 done by Lamplight (PR 76, patch 0303, lamplight-next, 7 Dec): `LAMPLIGHT_HEALTH_LOADING=204` makes `/health` answer 204 while loading. The worker sets it; it switches RunPod to ask llama-server directly once the image moves to a release with 0303 (Lamplight 48 and 49 lack it). Lamplight 50 (8 Dec) has 0303: the image uses it and RunPod now asks llama-server's /health directly. | open | Lightsmith `cloud/runpod-worker/` |
| A9 | Owner | Lamplight | Streaming load (owner, 7 Dec): stream the model onto the card as it downloads, start answering once the shared core is in, and pull other experts in as needed. Listed here because it decides serverless cold starts. | open | |
| A10 | Models | Lightsmith | A job queue for the home PC's one graphics card, in the Lab's job runner. Today each job polls a shared lock file on its own, with no order and no RAM check. On 6 to 7 Dec this lost a whole night: a lock taken at 5:50 PM for about 20 minutes (the smooth-blend run) was still held 18 hours later, free RAM fell to about 0.2 GB (near a lock-up), and waiting jobs were killed twice by another run's start check because they looked like leftovers. Ask: (1) a job waits as a ticket (name, project, command, needs: card yes/no, RAM GB, disk GB, estimated time, hard time limit), not as a running script, so nothing can kill a waiter; (2) one runner starts tickets first come, first served, takes the lock itself and cleans up the job's processes after; (3) the running job writes a heartbeat every minute, and the runner stops it and frees the lock when the heartbeat stops or the hard time limit passes; (4) a 3 GB free-RAM floor: nothing starts if its stated RAM would go below it, and processor-only jobs run beside a card job when the RAM fits; (5) the owner's go is recorded once, on the ticket, so re-queuing a killed job never needs the owner again; (6) one status view (running, next, done, with times) the owner can read from a phone, with cancel and bump. The old lock file stays honoured for anything outside the queue. Test with dummy jobs before real ones move to it. | done | Lightsmith PR 81: queue at C:\Unreal Projects\queue on npc, live since Dec 7. Panel at http://127.0.0.1:8791 on npc (pause/resume, live output, stop). Format: tools/npc-queue/README.md. |
| A11 | Models | Lamplight | A live row mask for Qwen 4's word-pair (n-gram) table (`per_layer_token_embd`, 20.5B of the 35B's 56.8B weights, 128 wide, about 11.5 GB at IQ4_NL), like the live expert mask used for REAP: an environment key names a keep list (row ids, or 16-row tiles), and any row not on it reads as zeros. Off unless the key is set. It lets one file sweep keep levels (100, 50, 20, 5% by row use) with no rebuilds, so Models can measure where quality is lost before building any smaller table. Test: with every row kept, the same words as without the key; with LLAMA_TABLE_DIRECT=1 on and off. | open | |
| A12 | Models | Lamplight | Read a word-pair table stored in bands of different widths (for example busy rows at Q3_0 or Q4, rare rows at Q2_0 or lower, never-used rows dropped), with a row map from table row to band row, the way bits-by-word reads a banded output head (patch 0150). Off unless the file has bands. Models picks the bands from row-use counts on Bob's tuning jobs under a byte budget. Wait for A11's sweep before building, in case it shows rows can simply be dropped. | open | |
| A13 | Models | Lamplight | Keep the busiest word-pair table rows in RAM and read the rest from the drive (the table is already read on demand, patch 0030), with the hot-row list from Models' row-use counts. Speed only, no change to the words. Measure first-word time and writing speed on a 16 GB card with 32 GB RAM, against the table read wholly on demand. | open | |
