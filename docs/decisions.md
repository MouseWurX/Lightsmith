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
- **2026-12-07. Lightsmith pins Lamplight itself.** The engine comes from `MouseWurX/Lamplight` releases named
  `lamplight-<n>b<base>`, starting with `lamplight-48b12359` (the first that loads Qwen 4), not from Bob's
  `brain-engine-` releases. The generator (`brain/tools/engine-releases.mjs`) keeps the pin. Qwen 4's MTP stays off
  until a Lamplight release with the draft-mtp fix (patch 0300).
