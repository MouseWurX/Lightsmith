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
- **2026-12-06. The window carries out its own switches, with a patched renderer.** Notifications, read aloud, the
  wake word, the tray, the global shortcut and launch at startup are done by the window (`app/src/desktop/`, the chat
  page), not the brain, as Bob's Electron shell did. Lightsmith's preferences file is shared by the settings page and
  the window (`shell/src/prefs.rs`). Keeping the program in the tray needs the close button to be the app's choice and
  a hidden window to keep running, which egui_software_backend 0.0.3 can't do, so a copy with three small marked
  changes lives in `third_party/egui_software_backend` (PATCHES.md) through `[patch.crates-io]`, to offer upstream.
  Linux needs no GTK: the tray is StatusNotifierItem over D-Bus, and where the desktop shows no tray the close button
  closes as before.
