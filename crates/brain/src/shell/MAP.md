# crates/brain/src/shell: code map

The app shell's routes (slice 11 of the Rust-brain-only plan): what Lightsmith's window, its updates and the computer
around it ask of the brain. All in route group `shell` (`../lib.rs` `ROUTES`), off until the switch-over turns every
group on. Handoff: [docs/handoffs/app-shell-routes.md](../../../../docs/handoffs/app-shell-routes.md).

| File | What it holds |
|---|---|
| `mod.rs` | The module list, `LOCAL_ONLY` (the 403 words for a phone or another computer) |
| `window.rs` | The window's line: tagged JSON lines on stdout and answers on stdin, as Bob Light's window program spoke (`../../../app/src/host.rs` reads them). `attach_stdio` is called by the program that runs the brain for the window (bob-core, at the switch-over). POST /api/window-front, /window-bar, /watchdog/restart, /quit, /wake (the chat desk's `wake_for_typing`) |
| `open.rs` | POST /api/open (open, or show in folder), /open-at (file:line in your editor), /clipboard; GET /api/file/doc (a document's words for the side panel, `agent/doc_text.rs`), /file/pdf (a real PDF while Documents in the side panel is on) |
| `save.rs` | POST /api/save-as (pictures, clips, songs as another type through the Office Hand's helpers; FFmpeg missing gives the Set it up card) and /diagram/save (PNG, SVG or PDF the window drew, checked) |
| `help_bundle.rs` | GET and POST /api/help-bundle: HANDOFF.md, logbook, errors, settings, facts, last chats, scrubbed; the brain's own note only from an idle loaded chat brain |
| `update.rs` | GET /api/update/check (Lightsmith's own GitHub releases), POST /update/start (says where the installer is), /update/restart (the update window's flag); GET and POST /api/uninstall (Inno Setup's uninstaller after the app closes; ticked data and model folders with Bob's never-remove rules) |
| `coding_agents.rs` | Coding agents: POST /api/coding-agents (settings, add, pick, sign in, Claude Code status hooks), /api/coding-agents/<id>/(ask, stop, pass, change, remove), /coding-agents/ask (agent to agent, with its run's token), /coding-agents/hook (Claude Code's hooks). One list per home in memory; programs behind `Spawn` (tests pass a fake). GET stays in `../rooms.rs`, which shows this list once it is made |
| `coding_agents/tests.rs` | Runs read as they go, resume, chains, refusals, hooks in and out, readers and launch plans |
| `agent-ask.mjs` | Bob's script one agent runs to ask another (written next to the settings for each run that may hand work on) |

The window's Real side is in `../outside.rs` (`Outside::window`, `window_ask`, `launch`); tests pass a fake `Outside`.
