# Handoff: the app shell's routes in the Rust brain (slice 11)

Ports what Lightsmith's window, its updates and the computer around it ask of the brain (Bob 8fb590e: server.js,
update-routes.js, update.js, uninstall.js, files-routes.js, files.js openFile and docPeek, job-open.js, save-routes.js,
save-as.js, diagram.js saveExport, help-bundle.js, coding-agents.js) to `crates/brain/src/shell/`, so these routes no longer
need Bob's Node brain once the switch-over (slice 17) runs every group in Rust.

## Code map locations

- [crates/brain/src/shell/MAP.md](../../crates/brain/src/shell/MAP.md): every file and route.
- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `outside.rs` (`Outside::window`, `window_ask`, `launch`), `files.rs`
  (`resolve_mention`, `allowed_file`, `output_dirs`, `OPEN_OK` now shared), `rooms.rs` (`view_of`; GET
  /api/coding-agents shows the running list).
- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): `live.rs` `Desk::wake_for_typing`, `env_now`, `office_run`;
  `office_hand.rs` `picture_job`, `media_job`, `Ox::ffmpeg` shared with Save as.
- `crates/brain/src/lib.rs`: `ROUTES` group `shell`; `Call::origin` and `Call::hook_key`, filled by `crates/core/src/routes.rs`.

## Where it stands

Every route in slice 11 answers in Rust, in group `shell`:

| Route | Rust | Differs from Bob, and why |
|---|---|---|
| POST /api/window-front, /window-bar | `window.rs` | none (the bar has nothing to paint: the system title bar stays, as in Bob Light) |
| POST /api/watchdog/restart, /quit | `window.rs` | Lightsmith wording; the window closes and starts the app again (see the next step) |
| POST /api/wake | `window.rs`, `Desk::wake_for_typing` | Bob stays light when another Bob is likely to think the message (Bob-Net, not ported) |
| POST /api/open, /open-at, /clipboard | `open.rs` | without the window, a Mac and Linux open through `open` and `xdg-open` where Node refused |
| GET /api/file/doc, /file/pdf | `open.rs` | none |
| POST /api/save-as, /diagram/save | `save.rs` | make_diagram's save_to copy isn't waited for (the chat's make_diagram isn't ported) |
| GET and POST /api/help-bundle | `help_bundle.rs` | Lightsmith's own HANDOFF.md (its repository, CODEMAP, handoffs); no engine checks or speed history in facts.json yet; the brain's note has no time limit (Lightsmith's rule for model calls) and asks /health first |
| GET /api/update/check, POST /update/start, /update/restart | `update.rs` | checks github.com/MouseWurX/Lightsmith releases; Update says where the installer is instead of replacing the program (that is a change to people's computers and waits for the owner's go) |
| GET and POST /api/uninstall | `update.rs` | runs Inno Setup's unins000.exe after the app closes; ticked data and model folders are removed first with Bob's never-remove rules; Windows only, as Bob's |
| POST /api/coding-agents, /coding-agents/* | `coding_agents.rs` | none in behaviour; wording says Lightsmith |

Tested: `cargo test --release -p lightsmith-brain --lib shell` (window line and questions, editor links, Save as
rules, update comparisons and installers, scrubbing and error lines, coding agents end to end with a stand-in program:
runs, resume, chains with Codex kept quiet, refusals, Claude Code hooks in and out, readers and launch plans).
No parity cases against Node: Bob's answers here depend on Bob's own window (Electron) and Bob's own GitHub, which
Node can't give in the parity runner. Not yet checked in the app.

## Next step

1. Switch-over (parity thread, `crates/app/src/host.rs`, `crates/core/src/main.rs`): when bob-core runs for the window without
   Node, call `lightsmith_brain::shell::window::attach_stdio()` at start, give bob-core a piped stdin, keep reading
   its stdout after "listening" for lines tagged "\u{1}bob ", and pass them to `host::handle`. Host today treats
   "restart" as quit; for /api/watchdog/restart it should start the app again.
2. kit.yml: set `LIGHTSMITH_COMMIT` (the commit) when building, so the update check can compare preview releases.
3. A real Update that downloads and runs the installer needs the owner's go (it changes people's computers).

## What failed

Nothing so far.

## Checked against the do-not-port limits

Checked against the unhobble rules (Dec 21). Nothing here caps a model's calls or steps, adds a card, or puts a
whole-request time limit on a model server (the help bundle's note asks the loaded brain only after `/health`, with
no time limit). Kept from Bob on purpose: at most 4 coding-agent hand-ons in a row (a loop guard, said plainly in the
agent's log or the 429 answer, like the repeat guard) and twelve coding agents. Changed from Bob: an agent waiting
on another for more than 30 minutes now gets a plain "still working" line instead of a bare state. Coding agents stay
off by default (separate programs that send your code out; listed in docs/default-on.md). Uninstall keeps its typed
"remove" (it deletes the user's files).
