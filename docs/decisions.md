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
- **2026-12-06. Pages open a chat through `Ctx::open_chat`.** A page that wants a saved chat shown (Projects, later
  Find) sets `cx.open_chat` to the chat's id and `cx.go_to` to "chat"; the Chat page takes it the next time it is
  drawn. One field, not a general message bus between pages, until a second kind of hand-over needs one.
