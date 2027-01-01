# Code map

Where everything in Lightsmith lives, one line each. **Every pull request updates this file and the `MAP.md` beside
what it adds, moves or removes** (see [AGENTS.md](AGENTS.md)). Each crate or folder keeps a `MAP.md` beside it with the
detail; this file links them all.

## Maps

- [crates/MAP.md](crates/MAP.md): every Rust crate.
- [ops/MAP.md](ops/MAP.md): programs that run outside the app.
- [docs/MAP.md](docs/MAP.md): everything written for people.
- [crates/brain/PORT.md](crates/brain/PORT.md): the brain, route group by route group.
- [crates/app/MAP.md](crates/app/MAP.md)
- [crates/brain/skills/MAP.md](crates/brain/skills/MAP.md): crates/brain/skills: the built-in skills.
- [crates/brain/src/MAP.md](crates/brain/src/MAP.md)
- [crates/brain/src/agent/MAP.md](crates/brain/src/agent/MAP.md): The chat turn: Node map and Rust port.
- [crates/brain/src/shell/MAP.md](crates/brain/src/shell/MAP.md): The app shell's routes (window, open, save as, help bundle, updates, removal, coding agents).
- [crates/brain/tools/bench-facts/MAP.md](crates/brain/tools/bench-facts/MAP.md): benchmark facts for Lightwell: write, check, build packs.
- [crates/brain/tests/MAP.md](crates/brain/tests/MAP.md)
- [ops/runpod-worker/MAP.md](ops/runpod-worker/MAP.md)
- [forge/MAP.md](forge/MAP.md)
- [ops/installer/MAP.md](ops/installer/MAP.md): the Windows installer and how the Kit workflow builds and tests it.
- [crates/pages/activity/MAP.md](crates/pages/activity/MAP.md)
- [crates/pages/chat/MAP.md](crates/pages/chat/MAP.md)
- [crates/pages/files/MAP.md](crates/pages/files/MAP.md): Files page.
- [crates/pages/help/MAP.md](crates/pages/help/MAP.md)
- [crates/pages/lab/MAP.md](crates/pages/lab/MAP.md)
- [crates/pages/models/MAP.md](crates/pages/models/MAP.md): Models page.
- [crates/pages/plugins/MAP.md](crates/pages/plugins/MAP.md): Plugins.
- [crates/pages/settings/MAP.md](crates/pages/settings/MAP.md): Settings page.
- [crates/pages/tools/MAP.md](crates/pages/tools/MAP.md)
- [crates/shell/MAP.md](crates/shell/MAP.md)
- [ops/job-queue/MAP.md](ops/job-queue/MAP.md)
- [crates/ui/src/MAP.md](crates/ui/src/MAP.md): Lightsmith UI (design system).

## Handoffs

One per pull request in [docs/handoffs/](docs/handoffs/):

- [quit-fully.md](docs/handoffs/quit-fully.md): quitting ends the window, the brain and its engines, also on Windows.
- [repo-layout.md](docs/handoffs/repo-layout.md): the four-folder repository layout (22 Dec 2026).
- [readme-look.md](docs/handoffs/readme-look.md): the README front page look and project logos (23 Dec 2026).
- [installable-release.md](docs/handoffs/installable-release.md): the Windows installer, the Lab's tool list in the left menu, Model builder job cards at 1280 px.
- [between-projects.md](docs/handoffs/between-projects.md): Between projects: Models, Lightsmith, Lamplight.
- [bob-parity.md](docs/handoffs/bob-parity.md): Bob parity (gap list and the Activity page).
- [turn-setup-refusals.md](docs/handoffs/turn-setup-refusals.md): turn setup refusals lifted in the Rust brain (loop helpers off, long coder retries, NOT_OFFERED, thinking on every step, brain slots, fitCtx).
- [mesh-settings.md](docs/handoffs/mesh-settings.md): Mesh (P2P Local Mesh, Bob's Bob-Net) settings (Settings, Devices) in the Rust brain.
- [mesh-cards-jobs.md](docs/handoffs/mesh-cards-jobs.md): sharing a graphics card and handing whole tasks between Mesh devices, Check links, Wi-Fi band, Mesh status.
- [mesh-pair-lend.md](docs/handoffs/mesh-pair-lend.md): Mesh pairing (find, number check, Pair a computer) and lending or borrowing a brain for chat replies.
- [mesh-files.md](docs/handoffs/mesh-files.md): sending files, folders and models between Mesh devices (brain, accept card, Settings panel).
- [benchmark-facts.md](docs/handoffs/benchmark-facts.md): the benchmark and textbook facts in Lightwell: how they are made and checked, counts, corrections, lookup fixes, next step.
- [rust-only.md](docs/handoffs/rust-only.md): Lightsmith on the Rust brain alone (the switch-over, slice 17; Node out of the kit, slice 18).
- [bob-489-port.md](docs/handoffs/bob-489-port.md): Bob PR 489's harness fixes in the Rust brain (calls written as text first), and the unhobbling audit (issue 38).
- [forge-console.md](docs/handoffs/forge-console.md): the Forge console (/api/lab/console/*) in the Rust brain.
- [session-pick-meaning.md](docs/handoffs/session-pick-meaning.md): Auto session (pick_session) and matching by meaning in the Rust brain (slice 8).
- [reminders-memory-folders.md](docs/handoffs/reminders-memory-folders.md): repeating reminders and the reminder pop-up, forget and expiring memories, per-project memories, pinned messages, Auto notes, folder sort, in the Rust brain.
- [hands-maker-routines-packs.md](docs/handoffs/hands-maker-routines-packs.md): the Routines, Maker and Tool packs Hands in the Rust brain.
- [max-effort-workflows.md](docs/handoffs/max-effort-workflows.md): Max and Effort workflows in the Rust brain (painter hat, phased coding, ANSWER_AGAIN, no-plan Max job, Max's plan card).
- [app-shell-routes.md](docs/handoffs/app-shell-routes.md): the app shell's routes in the Rust brain (slice 11).
- [maker-repo-off-node.md](docs/handoffs/maker-repo-off-node.md): made tools and tool packs on the app's own JavaScript engine, and repository jobs, with no Node.
- [hands-page-window-leftovers.md](docs/handoffs/hands-page-window-leftovers.md): the Hands page's clicks, More tools, the folder picker, the theme for Quick view and the downloads list in the Rust brain.
- [rust-brain-stack.md](docs/handoffs/rust-brain-stack.md): the Dec 21 Rust brain slice PRs merged as one stack, and how their conflicts were settled.
- [parity-stack-dec22.md](docs/handoffs/parity-stack-dec22.md): the Dec 22 Bob parity groups merged as one stack, and how their conflicts were settled.
- [rust-brain-tools.md](docs/handoffs/rust-brain-tools.md): Bob's tools and settings still to port to the Rust brain (Run Hand first).
- [models-engine-leftovers.md](docs/handoffs/models-engine-leftovers.md): finding and adding models, models of your own, gated and ACE-Step downloads, hot experts, step fit and the second brain's place in the Rust brain.
- [lab-routes-rust.md](docs/handoffs/lab-routes-rust.md): the last Lab routes still in Node, ported to the Rust brain (slice 13: Lessons, My Lab's extras, fNRI, Best answers; Teach it and the writer; the Forge console).
- [harness-computer-routes.md](docs/handoffs/harness-computer-routes.md): harness, crash, quiet, guest, everyday writes, users, check-ins and backup settings routes in the Rust brain (slice 10).
- [quick-brain.md](docs/handoffs/quick-brain.md): Edit his own messages, Quick follow-ups and Quick brain sees the job in the Rust brain.
- [pictures-to-brain.md](docs/handoffs/pictures-to-brain.md): pictures attached in chat reach the Rust brain (eyes brain or image parts), the reference shelf, picture edits.
- [telegram-discord-accounts.md](docs/handoffs/telegram-discord-accounts.md): the Telegram and Discord bots, email, calendar and web service forms, the password check, and schedules while the app is closed.
- [missing-chat-tools.md](docs/handoffs/missing-chat-tools.md): the last 14 chat tools offered but not ported (passwords, API calls, spelling, meeting notes, text in pictures, code map, git, tool call log, diagrams and more).
- [setting-tools.md](docs/handoffs/setting-tools.md): the Receipt tracker, 3D parts, Advanced workshop, Pictures to 3D and Discord tools in the Rust brain.
- [brain-port-lab-run5.md](docs/handoffs/brain-port-lab-run5.md): brain port lab-run5 (more Lab jobs).
- [brain-port-slice6.md](docs/handoffs/brain-port-slice6.md): PR #30, brain port slice 6 (the Lab's job runner).
- [chat-list-tucked.md](docs/handoffs/chat-list-tucked.md): the chat list, tucked behind the main menu until the pointer rests on its edge.
- [chat-memory.md](docs/handoffs/chat-memory.md): chat memory (trim old chat, never stop).
- [chat-memory-routes.md](docs/handoffs/chat-memory-routes.md): chat and memory write routes in the Rust brain (slice 9).
- [cloud-brains.md](docs/handoffs/cloud-brains.md): cloud brains.
- [email-calendar.md](docs/handoffs/email-calendar.md): Read email, Organize email and Read calendar in the Rust brain.
- [downloads-setup.md](docs/handoffs/downloads-setup.md): engine and model downloads, models found on the drives, the Programs tab.
- [model-memory.md](docs/handoffs/model-memory.md): how much memory the chat model takes: its starting size, one load, unloading when unused, setup's default model.
- [default-on.md](docs/handoffs/default-on.md): on by default once it works (front door, audit of every off switch).
- [everyday-plugin.md](docs/handoffs/everyday-plugin.md): Everyday plugin.
- [file-search.md](docs/handoffs/file-search.md): instant file search (fuzzy name index, find_files, Ctrl+K and Files page results).
- [files-page.md](docs/handoffs/files-page.md): Files page.
- [game-switch-blender-refusal.md](docs/handoffs/game-switch-blender-refusal.md): game switch, our Blender link, Answer without refusing, 2M and 4M context, PDF glyph names and the install quick check (gap group 9C).
- [find-and-help.md](docs/handoffs/find-and-help.md): Find anything (Ctrl+K) and Help (F1).
- [forge-ways.md](docs/handoffs/forge-ways.md): the Forge in Lightsmith, its four ways, and the rental watchdog.
- [knowledge-library.md](docs/handoffs/knowledge-library.md): knowledge library for benchmarks.
- [meaning-search.md](docs/handoffs/meaning-search.md): search by meaning on big packs: engine sizes, resuming, fair scoring.
- [looked-up.md](docs/handoffs/looked-up.md): remembering what the web answered: the Looked up pack, its rules, its page.
- [knowledge-bases.md](docs/handoffs/knowledge-bases.md): UniProt, MeSH, ChEBI and USDA foods as Lightwell facts packs.
- [equation-reader.md](docs/handoffs/equation-reader.md): equations a PDF only draws (matrices, sums, systems), read by two small models and kept only when both agree and match the PDF.
- [pdf-maths.md](docs/handoffs/pdf-maths.md): maths in PDFs (fractions, roots, powers, drawn letters), how it was checked against publishers' own files, what is still marked unreadable.
- [rattle-pack.md](docs/handoffs/rattle-pack.md): Rattle and AnTT (Anthropic's proof language) as a Lightwell pack, whole programs kept whole.
- [lightwell-reader.md](docs/handoffs/lightwell-reader.md): equations, tables and code kept whole from page to fact, and what lookup and Sort compare.
- [lightwell-lookup.md](docs/handoffs/lightwell-lookup.md): Lightwell lookup order and links (serving facts to the model).
- [lightwell-browse.md](docs/handoffs/lightwell-browse.md): the model going through Lightwell by its tree and links.
- [knowledge-star-citizen.md](docs/handoffs/knowledge-star-citizen.md): lookup and the Star Citizen knowledge base.
- [coding-jobs.md](docs/handoffs/coding-jobs.md): a list of coding jobs run with nobody watching, each in its own folder and sandbox (handoffs issue 205).
- [hf-names.md](docs/handoffs/hf-names.md): a standard quant type in every GGUF name uploaded to Hugging Face (handoffs issue 95, Bob PR 511): `kc_hf_name_ok`, the kit check and the Forge's publish_dir.
- [voice-routes.md](docs/handoffs/voice-routes.md): voice routes in the Rust brain (slice 14): Talk with Bob's settings and xAI key, samples clear, Bob's own ears, Ollama and address hearing, Talk through xAI.
- [word-table.md](docs/handoffs/word-table.md): word-table-only training for Qwen 4 (handoffs issues 52 and 65): Lab job, Forge plan, trace import, export, held-out compare, model 1b on this machine (freed rows through ple2).
- [lab-teach-write-build.md](docs/handoffs/lab-teach-write-build.md): the Lab's write, mistakes, build, teach and Hugging Face look-up routes in the Rust brain.
- [lab-heal-wicktrim.md](docs/handoffs/lab-heal-wicktrim.md): heal after a cut, and WickTrim, in Make a brain.
- [lab-lesson-filter.md](docs/handoffs/lab-lesson-filter.md): Lab lesson filter and guards.
- [lab-quality.md](docs/handoffs/lab-quality.md): Lab quality checks and the held-out test.
- [lab-train-every-expert.md](docs/handoffs/lab-train-every-expert.md): train every expert on big MoE models (Lab gap 8, ask A5).
- [gsq-rco-models.md](docs/handoffs/gsq-rco-models.md): GSQ-RCO models and their uncensored versions in the catalogue.
- [lamplight-pin.md](docs/handoffs/lamplight-pin.md): Lightsmith's own Lamplight pin.
- [engine-plans-all.md](docs/handoffs/engine-plans-all.md): from Lamplight 60 only settings a person picked are passed to the engine.
- [making-tools.md](docs/handoffs/making-tools.md): making pictures, clips, sound effects and songs in the Rust brain.
- [models-page.md](docs/handoffs/models-page.md): Models page.
- [old-models-removed.md](docs/handoffs/old-models-removed.md): Bobert 35Bob, Riker 28Bob and Bill 20Bob out of the catalogue and the Forge plans.
- [newer-chat-features.md](docs/handoffs/newer-chat-features.md): a specialist per chat, plain answers, decisions kept for review, the walk-through card, Save as a lesson, and Bob's December Effort changes.
- [no-data-out.md](docs/handoffs/no-data-out.md): no data out (Lightsmith sends no usage data).
- [untested-planners.md](docs/handoffs/untested-planners.md): the bit planners that skipped tests, removed 25 Dec 2026.
- [job-queue.md](docs/handoffs/job-queue.md): the job queue and runner.
- [repo-cleanup.md](docs/handoffs/repo-cleanup.md): repository cleanup of 8 Dec 2026.
- [one-brain-swaps.md](docs/handoffs/one-brain-swaps.md): needless brain swaps in One brain mode.
- [plain-wording.md](docs/handoffs/plain-wording.md): plain wording (no Bob flavour in the prompt, minutes or window).
- [qwen4-reasoning-effort.md](docs/handoffs/qwen4-reasoning-effort.md): every Qwen 4 request names its reasoning effort, and gets its earlier reasoning back within the job ([think-back-trial.md](docs/think-back-trial.md)).
- [run-code.md](docs/handoffs/run-code.md): run_code (Code sandbox).
- [run-lineage.md](docs/handoffs/run-lineage.md): Lab run comparison with lineage, and the lesson ledger.
- [serverless-runpod.md](docs/handoffs/serverless-runpod.md): Big open models on RunPod serverless.
- [settings-forms.md](docs/handoffs/settings-forms.md): settings forms (Bob parity workstream 7, part 1).
- [settings-panels.md](docs/handoffs/settings-panels.md): settings panels (Bob parity workstream 7, part 2).
- [settings-themes.md](docs/handoffs/settings-themes.md): window themes and custom themes (Bob parity workstream 7, part 3).
- [skills.md](docs/handoffs/skills.md): Skills: short how-to-work guides the harness loads when a job needs them.
- [prompt-reuse.md](docs/handoffs/prompt-reuse.md): the turn note stays inside its message, so an engine keeps the prompt it has read.
- [deleted-model-files.md](docs/handoffs/deleted-model-files.md): a deleted model file or dead link no longer hides another copy with the same name.
- [added-model-names.md](docs/handoffs/added-model-names.md): a model file you added is found from its own list entry and shown by its name.
- [split-models.md](docs/handoffs/split-models.md): split models as one model, the lookup table in its own file (`--ple`, DeepSeek V4.1), placed by real size up to Lamplight 56.
- [tacco.md](docs/handoffs/tacco.md): TACCO (Star Citizen plugin).
- [chat-heads.md](docs/handoffs/chat-heads.md): Claude, OpenAI and Gemini chat heads on your own key, key files, the GitHub token.
- [lab-rentals.md](docs/handoffs/lab-rentals.md): Jobs on rented GPUs, offer cards in chat, the made tools' scorecard.
- [lab-newer-tools.md](docs/handoffs/lab-newer-tools.md): Bob's Lab tools since Dec 6: experts from several models, more merge ways, Teach with parents, rented Lab jobs, Fit a big model.
- [lab-before-after-maps.md](docs/handoffs/lab-before-after-maps.md): Lab, Before and after maps: original, cut and healed model compared expert by expert, as pictures for a model card.
- [rust-safety.md](docs/handoffs/rust-safety.md): Quarantine, Lock my chats and memory and the secrets limit in the Rust brain.
- [text-size.md](docs/handoffs/text-size.md): text size (desktop density type scale).
- [tidy-and-chat-actions.md](docs/handoffs/tidy-and-chat-actions.md): Tidy up with every setting on, Try again and Edit, guest chats and Sum up and carry on in the Rust brain.
- [delete-chats.md](docs/handoffs/delete-chats.md): deleting one or several chats from the chat list.
- [tool-leftovers.md](docs/handoffs/tool-leftovers.md): the last tool refusals in the Rust brain: spreadsheets (real .xlsx), printing, Save as, Maestro and ComfyUI, calendar edge cases, "Check done when nothing was found".
- [routines-n8n.md](docs/handoffs/routines-n8n.md): n8n import, every routine step and start, Ollama steps and Watch web pages in the Rust brain.
- [tools-routines.md](docs/handoffs/tools-routines.md): Tools page and Routines page (parity workstreams 9 and 10).
- [people-backups-checkins.md](docs/handoffs/people-backups-checkins.md): Switch user, the lock screen, backups and check-ins in the Rust brain.
- [web-search.md](docs/handoffs/web-search.md): Web search in the Rust brain.

## Where things live

    window (app/ + crates/pages/* + crates/ui/ + crates/shell/)  ->  front door (crates/core/)  ->  brain (crates/brain/ or Bob's Node brain)  ->  Lamplight

## Window

| Path | What it is |
|---|---|
| `crates/app/src/main.rs` | The main window: the navigation rail, the brain connection and event stream, and the page list (`pages()`, one line per page). |
| `crates/app/src/host.rs` | Finds a running brain or starts bob-core `--window` (the Rust brain; no Node), and stops it on close. |
| `crates/shell/src/lib.rs` | The contract between the window and its pages: the `Page` trait, `Ctx` (`spawn` runs brain calls off the drawing thread, `go_to` switches pages). |
| `crates/ui/src/tokens.rs` | Design tokens: type scale (13 pt body), colour roles, spacing, radii, icon and control sizes. |
| `crates/ui/src/widgets.rs` | The only components pages use: button, switch, badge (dot plus word), setting row, connector row, heading, search, wizard card. |
| `crates/ui/src/icons.rs`, `crates/ui/line-icons.js` | Line icons, drawn from one shared file. |
| `crates/ui/src/screens.rs`, `crates/ui/settings-catalog.json` | The settings window and first-run setup screens; every Bob setting mapped to its section and new wording. |
| `crates/ui/src/bin/lightsmith-shot.rs` | Pictures of the screens with no window (`--features shot`). |

## Pages (`crates/pages/*`, one crate each)

| Path | What it is |
|---|---|
| `crates/pages/chat/src/lib.rs` | Chat: the page's calls to the brain (chats, history, send, approve, stop, redo, edit, delete, Undo, attachments). |
| `crates/pages/chat/src/model.rs` | Chat state with no drawing: turns, reasoning panels, approval cards, Effort. |
| `crates/pages/chat/src/view.rs` | Draws the chat: chat list, messages, cards, composer. |
| `crates/pages/chat/src/voice.rs` | Read aloud and push-to-talk on the brain's voice API. |
| `crates/pages/activity/src/lib.rs` | Activity: draws tasks, the model's state and downloads; sends each button's call. |
| `crates/pages/activity/src/model.rs` | Activity rules with no drawing: which buttons each task or download gets, their wording, and the call each sends. |
| `crates/pages/lab/src/lib.rs`, `kit.rs` | The Lab page and the tool contract its tools share (owner review area). |
| `crates/pages/lab/src/tools/*` | One module per Lab tool (Forge, builder, datasets, benchmarks, fine-tuning, quantization ladder, router tracing and more); `tools/mod.rs` lists them in order. |
| `crates/pages/help/`, `crates/ui/help.md` | Help (F1) and Find anything (Ctrl+K); every page adds a `## Title {#page-id}` topic to `crates/ui/help.md`. |
| `crates/pages/files/` | Files: what the assistant made, with preview and open-in-folder, and the References shelf; see its MAP.md. |
| `crates/pages/models/` | Models: the catalog with fit to this computer, downloads, models on this computer, roles; see its MAP.md. |
| `crates/pages/tools/` | Tools (Hands: folders, recipes, file jobs, made tools, connected apps, schedules) and Routines (list, runs, step editor, n8n import); see its MAP.md. |
| `crates/pages/plugins/src/lib.rs` | Plugins: catalog, install, update, remove; adds installed plugins' pages to the rail. |
| `crates/pages/plugins/src/store.rs`, `spec.rs` | Where plugins live and how they download (sha256-checked); a plugin's page file. |
| `crates/pages/plugins/src/views/*` | The views plugin pages can name: Adventure, Games, Journey, Star Citizen co-pilot. |
| `crates/pages/plugins/src/bin/make-catalog.rs` | Writes `crates/pages/plugins/catalog/catalog.json` from the plugin folders. |
| `crates/pages/settings/src/lib.rs` | Settings page and first-run setup, wired to the brain. |
| `crates/pages/settings/src/routes.rs`, `routes.json` | Where each setting is read and written in the brain's API. |
| `crates/pages/settings/src/setup.rs` | First-run setup filled from the brain (hardware check, recommended models). |
| `crates/pages/settings/src/client.rs` | HTTP to the brain (connect time limit only). |

## Small apps and shared clients

| Path | What it is |
|---|---|
| `crates/talk/src/net.rs`, `chat.rs` | Client for the brain's local API and the chat model, shared by quick view and the terminal. |
| `crates/quick/src/*` | Quick view: chat and ask box in a small native window; brain cube (`cube.rs`, off by default). |
| `crates/term/src/*` | The assistant in a terminal (`render.rs` is testable output). |

## Front door (`crates/core/`)

| Path | What it is |
|---|---|
| `crates/core/src/main.rs` | bob-core: the HTTP front door; `--rust <groups>` answers those groups from the Rust brain; `--brain none` and `--window` run it with no Node (a route not ported answers 501 by name). |
| `crates/core/src/starter.rs` | `--window`: what Bob's Node starter did before the brain loaded (home folder, first-run question, waiting move, config.json's port), over the window's tagged stdin/stdout lines. `wake()` is `--wake`: opens the app minimized when a schedule is due. |
| `crates/core/src/quick_check.rs` | `bob-core --quick-check`: an installer's check that this copy starts (temporary home, spare port, exit 0 or 1). |
| `crates/core/src/routes.rs` | The route table: what the front door answers itself. |
| `crates/core/src/door.rs` | The door for phones and paired devices: while phone access is on, listens on this computer's Tailscale and home addresses and lets a caller in with the passcode's cookie (POST /login). |
| `crates/core/src/proxy.rs` | Streams every other request to a Node brain and back, when bob-core is started with `--brain PORT` (parity tests and development only; the app never starts Node). |
| `crates/core/src/relay.rs` | With a Node brain behind it (`--brain PORT`, tests only), passes Node's reminder events on to the window while the Rust agent answers /api/events. |
| `crates/core/src/plugins.rs` | Plugin manifest and catalog rules (shared with the plugins page). |

## Brain (`crates/brain/`)

Bob's brain ported to Rust one route group at a time; status per group in [crates/brain/PORT.md](crates/brain/PORT.md).

| Path | What it is |
|---|---|
| `crates/brain/src/lib.rs`, `app.rs` | The `Brain`, the route dispatch, `may_answer` (always, with no Node behind). |
| `crates/brain/src/home.rs`, `config.rs`, `settings*.rs` | Bob's home folder in place; config and settings, read and written. |
| `crates/brain/src/agent/` | The agent loop, tools, Effort workflows, the live queue (`live.rs`); see its MAP.md. |
| `crates/brain/src/engine/` | The only Lamplight launcher (review area): arguments, start, health, stop, memory ladder. |
| `crates/brain/src/chats*.rs`, `history.rs`, `chat_*.rs` | Chats, history, search, pins, export and chat writes. |
| `crates/brain/src/models.rs`, `brains.rs`, `catalog.rs`, `shop.rs`, `model_*.rs` | Models on this computer, roles, the catalogue, downloads, model safety. |
| `crates/brain/data/catalog.json` | The shipped model catalogue: pinned files (link at an exact commit, bytes, sha256), fit and licence. Split models use `gguf-part-N` with `saveAs`, so a shared table (n-gram, Engram) is saved under each build's own shard name. GSQ-RCO entries: [docs/handoffs/gsq-rco-models.md](docs/handoffs/gsq-rco-models.md). |
| `brain/src/lab*.rs`, `forge.rs` | The Lab's routes (review area). |
| `brain/src/voice*.rs`, `runner.rs`, `engine/ears.rs` | Speech in and out: whisper.cpp, Piper, Kokoro, Chatterbox, Bob's own ears, Ollama, xAI (opt-in). See crates/brain/src/MAP.md, Voice. |
| `crates/brain/src/hands.rs`, `routines.rs`, `rooms.rs`, `everyday.rs`, `games.rs`, `storybook.rs` | Tools and permissions, routines, connected apps, everyday helpers, games. |
| `crates/brain/src/bots/`, `email_send.rs`, `wake_task.rs` | The Telegram and Discord bots (off by default), the email account's test email, and the Windows task that runs schedules while the app is closed. |
| `crates/brain/src/rent.rs`, `rental_run.rs` | Rented GPUs: settings and limits; jobs, machines and stopping them (review area: spends money). |
| `crates/brain/src/chat_heads.rs`, `agent/anthropic.rs`, `agent/responses.rs` | Company chat heads: keys, limits, prices, requests (review area: spends money, sends chats out). |
| `crates/brain/src/safety.rs`, `safety_routes.rs`, `vault.rs`, `secret_box.rs`, `crypto.rs`, `agent/quarantine.rs` | Lock, Lock my chats and memory (the scrambled files), quarantine, sealed secrets. Handoff: [docs/handoffs/rust-safety.md](docs/handoffs/rust-safety.md). |
| `brain/src/painter*.rs` | The picture engine's command lines and runs (sd-server through its API, sd-cli as the fallback). The chat's make_* tools are in `crates/brain/src/agent/making.rs`. |
| `crates/brain/src/outside.rs` | Every call to the outside world, so tests pass fakes. |
| `crates/brain/tests/` | Parity tests against Bob's brain (`parity.rs`, `golden/`, `homes/`) and the live loop tests. |

## Other folders

| Path | What it is |
|---|---|
| `crates/brain/skills/` | The built-in skills (short how-to-work guides the harness loads); see its MAP.md. |
| `ops/runpod-worker/` | The RunPod serverless worker for big open models; see its MAP.md. |
| `forge/` | The Forge: the runner for making models on rented GPUs; see its MAP.md. |
| `ops/job-queue/` | Windows scripts for the job queue on the home PC's graphics card (not part of the app build); see its MAP.md. |

## Repository

| Path | What it is |
|---|---|
| `AGENTS.md` | The rules for everyone (CLAUDE.md and GEMINI.md point here). |
| `docs/ARCHITECTURE.md`, `docs/decisions.md` | Intent, invariants, review areas; decisions (append-only). |
| `docs/parity.md` | What the window still lacks against Bob, by workstream, with status. |
| `docs/default-on.md` | Every switch that is off by default, and why (the on-once-it-works rule). |
| `docs/no-hobbles.md` | Bob's limits that are never ported (call caps, step limits, cards under Skip approvals, ...). |
| `crates/brain/src/people.rs`, `lock_reset.rs`, `backup.rs`, `checkins.rs`, `crates/core/src/routes.rs` (`lock_door`, `unlock`), `crates/talk/src/lock.rs`, `crates/ui/src/people.rs`, `crates/ui/src/lock_reset.rs`, `crates/app/src/door.rs`, `crates/quick/src/main.rs`, `crates/term/src/main.rs`, `crates/term/src/hush.rs` | People on one computer, the passcode door, a forgotten passcode, backups and check-ins. Handoff: [docs/handoffs/people-backups-checkins.md](docs/handoffs/people-backups-checkins.md). |
| `crates/brain/src/improve.rs`, `improve_run.rs`, `improve_rules.rs`, `improve_needs.rs`, `improve_lessons.rs`, `improve_lora.rs`, `improve_history.rs`, `skill_versions.rs`, `trial.rs`, `crates/pages/lab/src/tools/improve.rs`, `ops/job-queue/runner.ps1` (`away_only`), `docs/improve-sets.md` | Self-improvement: a scheduled run that finds weak points, edits skills and tests them while nobody uses the computer. Handoff: [docs/handoffs/self-improvement.md](docs/handoffs/self-improvement.md) |
| `docs/handoffs/` | One handoff file per pull request, kept current as the work moves. |
| `docs/migrating-from-bob.md`, `docs/bob-bugs-dec4.md` | Moving from Bob; Bob's 4 December bugs and where each stands. |
| `docs/RELEASES.md`, `docs/releases/` | The release runbook and release notes. |
| `.github/workflows/build.yml`, `kit.yml` | Build and test on Windows, Mac and Linux for ready pull requests; the kit build. |
