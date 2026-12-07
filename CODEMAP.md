# Code map

Where everything in Lightsmith lives, one line each. **Every pull request updates this file and the `MAP.md` beside
what it adds, moves or removes** (see [AGENTS.md](AGENTS.md)). Each crate or folder keeps a `MAP.md` beside it with the
detail; this file links them all.

## Maps

- [app/MAP.md](app/MAP.md): the main window, the rail and the page list.
- [shell/MAP.md](shell/MAP.md): the contract between the window and its pages.
- [brain/PORT.md](brain/PORT.md): the brain, route group by route group.
- [brain/src/MAP.md](brain/src/MAP.md): the Rust brain's modules.
- [brain/src/agent/MAP.md](brain/src/agent/MAP.md): the agent loop (the chat turn).
- [brain/tests/MAP.md](brain/tests/MAP.md): the brain's tests, parity homes and goldens.
- [pages/activity/MAP.md](pages/activity/MAP.md): Activity: tasks, the model's state, downloads.
- [pages/help/MAP.md](pages/help/MAP.md): Help (F1) and Find anything (Ctrl+K).
- [pages/files/MAP.md](pages/files/MAP.md): Files: made files and the References shelf.
- [pages/models/MAP.md](pages/models/MAP.md): Models: catalog with fit, downloads, models on this computer, roles.
- [pages/tools/MAP.md](pages/tools/MAP.md): Tools and Routines.
- [pages/plugins/MAP.md](pages/plugins/MAP.md): Plugins: the host and every plugin view.
- [pages/settings/MAP.md](pages/settings/MAP.md): Settings: forms, panels, first-run setup.
- [ui/src/MAP.md](ui/src/MAP.md): the design system and themes.

## Handoffs

One per pull request in [docs/handoffs/](docs/handoffs/):

- [bob-parity.md](docs/handoffs/bob-parity.md): the gap list and the Activity page (#29).
- [brain-port-slice6.md](docs/handoffs/brain-port-slice6.md): brain port slice 6, the Lab's job runner (#30).
- [chat-memory.md](docs/handoffs/chat-memory.md): trim old chat, never stop (#33).
- [everyday-plugin.md](docs/handoffs/everyday-plugin.md): the Everyday plugin (#36).
- [find-and-help.md](docs/handoffs/find-and-help.md): Find anything and Help (#40).
- [files-page.md](docs/handoffs/files-page.md): the Files page (#38).
- [models-page.md](docs/handoffs/models-page.md): the Models page (#41).
- [one-brain-swaps.md](docs/handoffs/one-brain-swaps.md): no needless brain swaps in One brain mode (#32).
- [settings-forms.md](docs/handoffs/settings-forms.md): Settings forms instead of raw JSON (#39).
- [settings-panels.md](docs/handoffs/settings-panels.md): Back up or restore, Health and Pair a phone panels (#45).
- [settings-themes.md](docs/handoffs/settings-themes.md): window themes and custom themes (#47).
- [tacco-alt-codes.md](docs/handoffs/tacco-alt-codes.md): TACCO and Alt Codes plugins (#34).
- [tools-routines.md](docs/handoffs/tools-routines.md): the Tools and Routines pages (#44).

## Where things live

    window (app/ + pages/* + ui/ + shell/)  ->  front door (core/)  ->  brain (brain/ or Bob's Node brain)  ->  Lamplight

## Window

| Path | What it is |
|---|---|
| `app/src/main.rs` | The main window: the navigation rail, the brain connection and event stream, and the page list (`pages()`, one line per page). |
| `app/src/host.rs` | Finds a running brain or starts Bob's brain program, and stops it on close. |
| `shell/src/lib.rs` | The contract between the window and its pages: the `Page` trait, `Ctx` (`spawn` runs brain calls off the drawing thread, `go_to` switches pages). |
| `ui/src/tokens.rs` | Design tokens: type scale, colour roles, spacing, radii. |
| `ui/src/widgets.rs` | The only components pages use: button, switch, badge (dot plus word), setting row, connector row, heading, search, wizard card. |
| `ui/src/icons.rs`, `ui/line-icons.js` | Line icons, drawn from one shared file. |
| `ui/src/screens.rs`, `ui/settings-catalog.json` | The settings window and first-run setup screens; every Bob setting mapped to its section and new wording. |
| `ui/src/bin/lightsmith-shot.rs` | Pictures of the screens with no window (`--features shot`). |

## Pages (`pages/*`, one crate each)

| Path | What it is |
|---|---|
| `pages/chat/src/lib.rs` | Chat: the page's calls to the brain (chats, history, send, approve, stop, redo, edit, delete, Undo, attachments). |
| `pages/chat/src/model.rs` | Chat state with no drawing: turns, reasoning panels, approval cards, Effort. |
| `pages/chat/src/view.rs` | Draws the chat: chat list, messages, cards, composer. |
| `pages/chat/src/voice.rs` | Read aloud and push-to-talk on the brain's voice API. |
| `pages/activity/src/lib.rs` | Activity: draws tasks, the model's state and downloads; sends each button's call. |
| `pages/activity/src/model.rs` | Activity rules with no drawing: which buttons each task or download gets, their wording, and the call each sends. |
| `pages/lab/src/lib.rs`, `kit.rs` | The Lab page and the tool contract its tools share (owner review area). |
| `pages/lab/src/tools/*` | One module per Lab tool (Forge, builder, datasets, benchmarks, fine-tuning, quantization ladder, router tracing and more); `tools/mod.rs` lists them in order. |
| `pages/help/`, `ui/help.md` | Help (F1) and Find anything (Ctrl+K); every page adds a `## Title {#page-id}` topic to `ui/help.md`. |
| `pages/files/` | Files: what the assistant made, with preview and open-in-folder, and the References shelf; see its MAP.md. |
| `pages/models/` | Models: the catalog with fit to this computer, downloads, models on this computer, roles; see its MAP.md. |
| `pages/tools/` | Tools (Hands: folders, recipes, file jobs, made tools, connected apps, schedules) and Routines (list, runs, step editor, n8n import); see its MAP.md. |
| `pages/plugins/src/lib.rs` | Plugins: catalog, install, update, remove; adds installed plugins' pages to the rail. |
| `pages/plugins/src/store.rs`, `spec.rs` | Where plugins live and how they download (sha256-checked); a plugin's page file. |
| `pages/plugins/src/views/*` | The views plugin pages can name: Adventure, Games, Journey, Star Citizen co-pilot. |
| `pages/plugins/src/bin/make-catalog.rs` | Writes `pages/plugins/catalog/catalog.json` from the plugin folders. |
| `pages/settings/src/lib.rs` | Settings page and first-run setup, wired to the brain. |
| `pages/settings/src/routes.rs`, `routes.json` | Where each setting is read and written in the brain's API. |
| `pages/settings/src/setup.rs` | First-run setup filled from the brain (hardware check, recommended models). |
| `pages/settings/src/client.rs` | HTTP to the brain (connect time limit only). |

## Small apps and shared clients

| Path | What it is |
|---|---|
| `talk/src/net.rs`, `chat.rs` | Client for the brain's local API and the chat model, shared by quick view and the terminal. |
| `quick/src/*` | Quick view: chat and ask box in a small native window; brain cube (`cube.rs`, off by default). |
| `term/src/*` | The assistant in a terminal (`render.rs` is testable output). |

## Front door (`core/`)

| Path | What it is |
|---|---|
| `core/src/main.rs` | bob-core: the HTTP front door; `--rust <groups>` answers those groups from the Rust brain. |
| `core/src/routes.rs` | The route table: what the front door answers itself. |
| `core/src/proxy.rs` | Streams every other request to the brain and back. |
| `core/src/plugins.rs` | Plugin manifest and catalog rules (shared with the plugins page). |

## Brain (`brain/`)

Bob's brain ported to Rust one route group at a time; status per group in [brain/PORT.md](brain/PORT.md).

| Path | What it is |
|---|---|
| `brain/src/lib.rs`, `app.rs` | The `Brain`, the route dispatch, `may_answer`. |
| `brain/src/home.rs`, `config.rs`, `settings*.rs` | Bob's home folder in place; config and settings, read and written. |
| `brain/src/agent/` | The agent loop, tools, Effort workflows, the live queue (`live.rs`); see its MAP.md. |
| `brain/src/engine/` | The only Lamplight launcher (review area): arguments, start, health, stop, memory ladder. |
| `brain/src/chats*.rs`, `history.rs`, `chat_*.rs` | Chats, history, search, pins, export and chat writes. |
| `brain/src/models.rs`, `brains.rs`, `catalog.rs`, `shop.rs`, `model_*.rs` | Models on this computer, roles, the catalogue, downloads, model safety. |
| `brain/src/lab*.rs`, `forge.rs` | The Lab's routes (review area). |
| `brain/src/voice*.rs`, `runner.rs` | Speech in and out. |
| `brain/src/hands.rs`, `routines.rs`, `rooms.rs`, `everyday.rs`, `games.rs`, `storybook.rs` | Tools and permissions, routines, connected apps, everyday helpers, games. |
| `brain/src/rent.rs` | Rented GPUs (review area: spends money). |
| `brain/src/safety.rs`, `secret_box.rs`, `crypto.rs` | Lock, quarantine, sealed secrets. |
| `brain/src/painter*.rs` | The picture engine's command lines and runs. |
| `brain/src/outside.rs` | Every call to the outside world, so tests pass fakes. |
| `brain/tests/` | Parity tests against Bob's brain (`parity.rs`, `golden/`, `homes/`) and the live loop tests. |

## Repository

| Path | What it is |
|---|---|
| `AGENTS.md` | The rules for everyone (CLAUDE.md and GEMINI.md point here). |
| `ARCHITECTURE.md`, `docs/decisions.md` | Intent, invariants, review areas; decisions (append-only). |
| `docs/parity.md` | What the window still lacks against Bob, by workstream, with status. |
| `docs/handoffs/` | One handoff file per pull request, kept current as the work moves. |
| `docs/migrating-from-bob.md`, `docs/bob-bugs-dec4.md` | Moving from Bob; Bob's 4 December bugs and where each stands. |
| `RELEASES.md`, `docs/releases/` | The release runbook and release notes. |
| `.github/workflows/build.yml`, `kit.yml` | Build and test on Windows, Mac and Linux for ready pull requests; the kit build. |
