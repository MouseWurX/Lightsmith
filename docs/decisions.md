# Decisions

Append-only: add new entries at the bottom, never edit old ones. If a decision changes, add a new entry that says
which one it replaces. Format: date, decision, why.

- **2026-11-30. Rewrite Bob in Rust.** Bob (Electron) was too heavy for handhelds with shared memory. A Tauri shell
  (Bob Light) was tried first and measured heavier on Windows (its web view is its own Chromium), so the new app
  draws its own interface in Rust with no web engine.
- **2026-12-01. The name is Lightsmith.** Bob's successor. MouseWurX stays the umbrella name; Lamplight stays the
  engine.
- **2026-12-01. Bob keeps working until Lightsmith beats it.** Nothing changes in Bob until Lightsmith beats it on
  the same tests and can be downloaded. Then one last Bob update points to Lightsmith and offers to move settings
  and chats; after that Bob gets security fixes only until an end-of-support date.
- **2026-12-01. Standard industry terms in the app.** The Rust app uses standard industry terms in what users
  read; code and Bob's files keep their old names until renamed.
- **Port rule. Parity before switching.** Each route group moves from Node to Rust only with a parity test against
  Bob's real brain (see `brain/PORT.md`).
- **2026-12-06. One rule file for all agents.** `AGENTS.md` holds the rules; `CLAUDE.md` and `GEMINI.md` load it.
  The repo, not any chat or agent memory, is where work state lives.
- **2026-12-06. Lightsmith carries Bob's history.** Bob's commits were merged in with `git merge -s ours` (history
  and contributors, no files). Bob's repository is not renamed, so Bob's own update check keeps working; at launch,
  open Bob issues move here and Bob is archived with a link.
- **2026-12-06. Release runbook first.** Releases follow `RELEASES.md`: tags `vX.Y.Z`, `SHA256SUMS.txt` with GitHub
  artifact attestations, a fixed hardware test order.
- **2026-12-06. Plugins keep their own data in `<home>/plugin-data/<id>/`.** An update replaces a plugin's folder,
  so settings and recordings a plugin view keeps (TACCO's game folder and recordings) live beside
  it instead. Removing a plugin leaves that folder.
- **2026-12-06. TACCO reads Star Citizen's local telemetry with our own small gRPC reader.** The game serves an
  undocumented gRPC stream on 127.0.0.1 (address in Game.log). We use h2 plus a hand-written protobuf reader instead
  of tonic and generated code, to keep the app small; read-only (the game's action calls are not used), and only an
  address on this computer is ever read.
- **2026-12-07. Cloud brains: a cloud model can be the chat brain, off by default.** One switch, "Cloud brains",
  shows a privacy card before it turns on; a cloud brain is then picked in Models, Cloud, and every turn on it says
  where the chat is going. Service addresses are fixed in `brain/src/cloud_brains.rs` (a settings file can't redirect
  chats); keys go to curl on its standard input only; no usage data or app headers are sent. Thinking is never at a
  service's maximum. Bob had cloud helpers only; this is new. Handoff: `docs/handoffs/cloud-brains.md`.
- **2026-12-07. No data out.** The owner's rule: nothing Lightsmith ships or starts may send usage data, MCP servers
  included. Every program Lightsmith starts gets each tool's documented off switch (`brain/src/no_data_out.rs`, the
  list from Bob's phone-home scan of the same day, reused rather than redone). It is always on with no setting: the
  "off by default" rule is for features, and sending usage data is never a feature. Tools with no switch (uv) ship as
  a trimmed copy of our own. The third-party Blender MCP add-on preset is left out.
- **2026-12-07. A knowledge library for benchmarks, searched on disk.** The owner wants lookup stocked with
  reference knowledge for the big public benchmarks (GPQA Diamond, Humanity's Last Exam, AIME, MATH-500, SWE-bench
  Verified, Terminal-Bench) and an on/off switch to compare. Packs live in `<home>/knowledge/` so updates never touch
  them, and are searched with tantivy (pure Rust, MIT, BM25 on disk) because gigabytes don't fit knowledge.rs's
  in-memory index. The owner chose to put benchmark questions and answers in too, as a pack of their own that can be
  ticked off; runs made with lookup on are labelled knowledge system tests, never the model's own score. Facts still
  never go into training. Handoff: `docs/handoffs/knowledge-library.md`.
- **2026-12-07. Skills are harness instructions, not training.** How-to-work knowledge (reviewing, citing, Lean proofs,
  model work) ships as short Markdown skills the harness loads on demand (`brain/skills/`, `brain/src/skills.rs`),
  editable at any time and working with every model. Training is kept for what a small model still fails after a skill
  is tried (the Lab quiz decides). Each job's own skill loads by itself; topic skills are picked by the model from a
  one-line list (`use_skill`) or forced with `/name`; the app never guesses with hints of its own. Nothing goes into the
  system prompt, so the engine's prompt cache holds. The tool-packs switch, also labelled "Skills" before, is now
  "Tool packs".
- **2026-12-07. Lab changes no longer wait on the owner's review.** The owner's rule: a Lab change merges once it
  works and a person can use it easily in the app; the Lab left ARCHITECTURE.md's review-required areas (spending
  money and renting machines stay there). Lab work, rentals and tests included, goes through the app's own Lab tools,
  not side scripts.
- **2026-12-07. Search by meaning beside keyword search, with a swappable model.** The Models project's ask, which the
  owner forwarded: lookups should find passages worded differently ("velocity" for "speed"). Each pack can carry a
  vector for every piece (signed bytes, scaled to length 1, beside its tantivy index), and a lookup blends keyword and
  meaning results by reciprocal rank fusion (k = 60), ties by pack and piece id so the prompt cache holds. The model
  is whatever GGUF embedding model Settings > Tools > Search by meaning names (blank is off, the default); the Models
  project picks it (Bob app/model-lab/specs/). It runs on its own Lamplight server through the engine launcher, always
  on the processor, so it never takes the card from the brain. Vectors from one model are never compared with
  another's. Brute force over the vectors, no approximate index, until a pack proves too slow.

- **2026-12-07. Lightsmith pins Lamplight itself.** The engine comes from `MouseWurX/Lamplight` releases named
  `lamplight-<n>b<base>`, starting with `lamplight-48b12359` (the first that loads Qwen 4), not from Bob's
  `brain-engine-` releases. The generator (`brain/tools/engine-releases.mjs`) keeps the pin. Qwen 4's MTP stays off
  until a Lamplight release with the draft-mtp fix (patch 0300).
- **2026-12-08. Lamplight 49, and Qwen 4 MTP from it.** The pin moves to `lamplight-49b12359`, whose patch 0300 stops
  draft-mtp crashing on Qwen 4, so Qwen 4 uses its MTP head from Lamplight 49 on (`QWEN4_MTP_FROM_BUILD`). Older
  Lamplight still never gets asked for it.
- **2026-12-06. MTP runs while the Conductor drives, and is never off without a note.** Bob's launcher
  (`src/llamacpp.js`, ported as-is on 2026-12-02) left a model's own MTP head out whenever the Conductor planned the
  load. The Conductor is the default from Lamplight 43, so "MTP for everyday models" (on by default) never reached
  Qwen 4, and nothing said so. No reason was recorded on either side. Now the head runs with the Conductor, the
  parity cases that differ from Bob say so (`unlikeBob` in `brain/tests/engine/cases.json`), and every load where a
  model has an MTP head but runs without it carries a note naming the setting or file that keeps it off
  (`extras::mtp_note`, guarded by `brain/tests/mtp_args.rs`). Speed gain on npc: see the pull request.
- **2026-12-06. Qwen 4 keeps MTP off until Lamplight runs its head.** On npc, Lamplight 12614 and 12617 crashed
  every time `--spec-type draft-mtp` was given for Qwen 4 (exit in the fit step; access violation with fit off).
  So `extras::QWEN4_MTP_FROM_BUILD` holds MTP back for qwen4exp, with a note in the chat, until a fixed build. The
  bug goes to Lamplight (request in `docs/handoffs/mtp.md`), not worked around here.
- **2026-12-08. Lamplight 50.** The pin moves to `lamplight-50b12359` (CUDA 13; Windows zip and Linux tar.gz, both
  checked against the release's `.sha256` files and by hashing the downloads). 50 is 49 plus `/health` answering 204
  while the model loads when `LAMPLIGHT_HEALTH_LOADING=204` is set. Lightsmith does not set that key yet, so the
  launcher behaves as on 49. The RunPod worker image stays on 49 until its own thread rebuilds it.
- **2026-12-08. Qwen 4 guesses 3 words with Qwen's new MTP head, 1 with any other.** Owner's decision (relayed
  from Lamplight, handoffs issue 28): Qwen 4 35B-A3B runs `draft-mtp` with `--spec-draft-n-max 3` by default, GUPPI
  on or off. Lamplight's RTX 5090: 196/147/167 tok/s against 86/119/118 plain (about 2x at 3 guesses also on a 16 GB
  card with part in RAM); output repeats run to run but is not word-for-word plain decoding, which the owner accepts.
  This holds for the new head only (Unsloth files from 7 Dec 2026). The older head loses at 3 guesses even on a full
  card (npc: 3 = 0.97x, 1 = 1.05x of plain), so it and any unrecognised head guess 1 word, with a note in the chat.
  Heads are told apart by Lamplight's fingerprint (sha256 over four F32 head tensors; no GGUF key marks the head),
  ported into `gguf.rs` and checked on npc's files (both 35B files there carry the old head). Replaces Bob's
  tableGuesses.
