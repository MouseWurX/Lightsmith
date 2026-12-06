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
