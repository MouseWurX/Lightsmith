# Porting Bob's brain to Rust

Bob's brain program (MouseWurX/Bob, `app/src`, about 83K lines of Node) moves into `lightsmith-brain` one route group
at a time. bob-core stays the front door: `--rust history,chats` (or `BOB_CORE_RUST`) answers those groups in Rust,
and everything else still goes to Node. Off by default. Node leaves when every group is here.

## Rules

- A group is ported only with a parity test: `tests/parity.rs` starts Bob's real brain on one copy of a test home and
  this crate on another, sends the same calls (`tests/cases.json`) and compares status and JSON. Only `BOB_APP`
  names the Bob to compare with live, never a checkout that happens to sit nearby; without it the answers recorded in
  `tests/golden/` stand in, and `tests/golden/BOB-COMMIT.txt` names the Bob commit they came from. Every run says
  which Bob it compared against. Record again (from Bob's main) after changing a case:
  `BOB_APP=<bob>/app LIGHTSMITH_RECORD=1 cargo test --release -p lightsmith-brain --test parity`.
- Keep Bob's behaviour and its tested defaults. Lamplight carries over unchanged.
- Brain calls: a connect timeout only, never a whole-request timeout; check `/health` before calling a server lost;
  keep the prompt prefix byte-identical to Node's so the server's cache works.
- Thinking is on only for plan and review steps. Higher Effort means more workflow, never more thinking. No thinking
  budgets.
- Rust answers only while the home has no passcode lock and no people's profiles (`Brain::may_answer`).
- Handlers never read the real computer in tests: homes live under `tests/homes/`, environment keys are passed in.

## While Node still runs

Node keeps its own copy of settings and chats in memory. So, until Node is gone:

- Routes that only read files can be switched on at once (Rust reads the files fresh on each call).
- Routes that write, or that report what Node is running (the engine, the queue), stay Node's. Their Rust ports are
  built and parity-tested now, and switch on together when Node leaves (the "cut-over" groups below).

### Chats while Node runs

Node keeps each chat it has opened in memory (brain-chats.js session) and writes `sessions/<id>.json` when a turn
ends (saveSession, in the turn's finally). Your message goes into memory as the turn starts, and Bob's replies and tool
steps as they come; none of it reaches the file until the turn is over. So /api/history read from the file is behind
Node's by the whole running turn (seconds for a quick answer, as long as the job for a long one), and then catches up
at once. Node also never re-reads a chat it holds: a chat file written by another path while Node holds that chat
(a phone carrying the same `phone-...` chat again, or a chat brought in under an id that was opened while empty) shows
in Rust at once and in Node only after a restart. Guest chats are never written, so only Node shows them.
/api/chats, /api/topics, /api/search and /api/pins read the files in Node too, so they match Node while it runs.

Writes that stay Node's until the cut-over: POST /api/msg/edit and /api/msg/delete (msg-menu.js), turn undo
(turn-changes.js), /api/chat/compact, /api/chat/redo, /api/chat/clear, fading in delete mode, the Topics changes
(/api/topics/*, /api/hk/*, /api/pin), /api/pins POST, and chat export (/api/chats/save, a file download, not JSON).

## Order and state

| Step | Group | Routes | State |
|---|---|---|---|
| 1 | history | GET /api/history | ported, parity-tested (cut-over: Node answers from memory, the file lags a running turn) |
| 1 | chats | GET /api/chats, /api/topics, /api/topics/messages, /api/search, /api/pins | ported, parity-tested (can switch on now: Node reads these from the files too) |
| 1 | settings | GET /api/settings | ported, parity on 3 homes (runtime fields: cut-over; see below) |
| 1 | status | GET /api/status, /api/brain | cut-over: parity on idle homes (fresh, status-coding, status-gaming); Ollama asked live, picture engine and queue as never started |
| 2 | engine | Lamplight start/stop, health, model load | cut-over: command line and Lamplight keys match Node on 16 starts and 6 engine picks (tests/engine_args.rs), start/health/stop/crash restart against a fake server (tests/engine_life.rs); beside role, shared graphics, step fit, hot experts and Bob-Net spread not yet ported |
| 3 | agent | POST /api/chat, /api/approve, /api/stop, GET /api/events: the agent loop, tools, Effort workflows | cut-over, wired: `--rust agent` sends the three POSTs to the Rust desk and bob-core streams /api/events itself (one frame per event, Bob's state and the waiting cards first, the 20 s beat, a closed window dropped); core/tests/agent.rs runs a turn through the front door against the fake model server |
| 3 | agent: requests | the /v1/chat/completions bodies of a turn, every Effort (src/agent, MAP.md) | ported for a default home: 170 requests in 60 recorded cases byte-identical, 7 more Max steps deliberately without thinking, 13 cases replayed only live (tests/prompts.rs); unported settings refused by name |
| 3 | agent: live loop | POST /api/chat, /api/approve, /api/stop, /api/events, GET /api/queue and POST /api/queue/{cancel,retry,pause,resume,move,remove,clear}, GET /api/turn-changes, POST /api/turn-undo (src/agent/live.rs, stream.rs, run_tools.rs, file_tools.rs, together.rs, stop_words.rs, handoff.rs, turn_changes.rs, chats.rs, self_help.rs) | cut-over: 73 recordings replayed live with the same requests, turn events, saved chat, older file and Undo records (tests/live.rs: every Effort and a mix of them in one chat, the core tools, write_file and edit_file with their diff cards, Allow all, the combined card with some steps ticked, reminders, search_files, show_made, offer_setup for a setting, bob_help, Stop on a card and mid-reply, Pause and Resume, stop, wait and wrap words, Undo, history trimming, jobs picked up from the last run, a slow healthy server), with queue.json, the queue events, the status line and the wake after a job as Node's; left: offer_setup for a download, park for Gaming, mid-job messages and the rest in MAP.md |
| 4 | models | GET /api/models, /api/roles, /api/hardware, /api/models/caps, /api/idle, /api/presets, /api/cloud | ported, parity on 2 brain homes (brains, brains-ollama) and every older home. /api/models and /api/idle are cut-over (Node's downloads, last folder scan, quiet time); /api/roles, /api/models/caps, /api/presets, /api/cloud and /api/hardware read only files, Ollama and the `Machine`, so they can switch on now |
| 4 | catalog | GET /api/catalog/latest | ported, parity-tested; cut-over: checkedAt, ok and why are Node's last check in memory (Rust gives the never-checked answer), the rest reads files |
| 4 | setup | GET /api/engines/check, /api/capabilities | ported, parity-tested; can switch on now (they read files and run `<engine> --help`). Bob has no GET /api/setup routes |
| 4 | ctx | GET /api/brain-ctx | ported, parity on 3 place homes; can switch on now (reads the brain files' headers, the engine's --help, Ollama and the `Machine`) |
| 4 | place | GET /api/brain-place, /api/guppi-cal | ported, parity on 3 place homes; cut-over: job, busy and run are Node's Lab job in memory (Rust gives nothing running) |
| 4 | speed | GET /api/speed-test, /api/pc-check | ported, parity on 3 place homes, Check this PC's Windows facts unit-tested; cut-over: running is Node's brain.speedTesting, and Check this PC leaves Node's own engine and painter (by process id) out of the other apps on the card |
| 4 | speed-log | GET /api/speed-log | ported, parity on 3 place homes; can switch on now (reads speed-log.json) |
| 4 | releases | GET /api/engines/latest | ported; parity on the answers made before GitHub is asked (no such engine, no build for this computer), the GitHub part unit-tested with a fake; can switch on now |
| 4 | voice | GET /api/talk, /api/voice/samples (voice.rs) | ported, parity on 2 voice homes (Kokoro, Piper and Chatterbox set up, samples saved and shipped, xAI picked with a key; nothing set up) and 5 older homes; can switch on now (Node reads settings, keys.json and the voice files on each call) |
| 4 | voice: run | POST /api/transcribe, /api/speak, /api/talk/hear, /api/talk/say, /api/voice/sample | cut-over, not wired: what each one starts or sends (whisper-cli, Piper, the Kokoro and Chatterbox worker with its job line, Bob's own ears and their request, Ollama, an OpenAI-style address, xAI's hearing and voice), the words read aloud, the voice per Bob and the words heard are byte-identical to Node's in 33 cases (tests/voice_args.rs); left: running them (the worker kept ten minutes, the ears' start and stop) and raw bodies in `Call` and `Reply` for the recording in and the sound out |
| 4 | voice: writes | POST /api/talk (talkWithBob, talkCloud, talkCloudVoice, the xAI key), /api/voice/samples/clear | Node's: settings.json and keys.json writes (the other settings writes' port) |
| 4 | hands | GET /api/hands (hands.rs) | ported, parity on 2 Hands homes (folders offered and allowed, recipes, file jobs and runs, tools Bob made in every state, tool packs, 20 connected apps with hands-run.js checkCommand's refusals, Sort and rename examples; everything off with the limits lifted and a file job Node can't read) and 3 older homes; cut-over: what is running, the made-tools sandbox check and the started connected apps are Node's memory (Rust gives a Bob that has started nothing) |
| 4 | hands: schedules | GET /api/hands/schedules | not started: the next run is worked out in the computer's own time zone, which `Machine` does not carry yet (as for rent), and Node renames a schedules.json it can't read while answering |
| 4 | hands: writes | POST /api/hands/{settings,stop,stop-all,hold,quick,undo,recipes,selftest,pwned,run-recipe,mytools,sandbox,mcp,packs,browser}, POST /api/hands/schedules | not started (cut-over: Hands' running commands, MCP apps, the Windows task) |
| 4 | lab | GET /api/lab/recipes, /api/lab/measures, /api/lab/brain-scores, /api/lab/runs (lab.rs) | ported, parity on 2 Lab homes (lesson sets of every kind, Challenges scores old and new, measurements, step runs; the Lab off) and 5 older homes; can switch on now (Node reads these files on each call) |
| 4 | lab-live | GET /api/lab/learn, /api/lab/guard, /api/lab/lessons | ported, parity on the same 7 homes; cut-over: ready, why, wake, busy, brain and ctx are Node's engine in memory (learnBrain); Rust gives Node's answer with no brain loaded |
| 4 | lab-live: diffusion | GET /api/lab/diffusion (lab_pages.rs) | ported, parity on 2 diffusion homes (the runner in Brain Engine's folder; brains of the diffusion kinds in any case, others and a file that isn't GGUF left out; the Lab off, 403) and the fresh home; cut-over: now (what is writing, or was last) is Node's memory, and Node lists the brains its shop held at start; Rust gives nothing written yet |
| 4 | lab-pages | GET /api/lab/steps, /api/lab/protocol, /api/lab/pipelines (lab_pages.rs) | ported, parity on 2 Forge homes (the Forge found with its scripts, lesson sets cleaned or not, a step job, a protocol job with its log, pairs and sweeps; the Forge named but missing; saved pipelines running, done and not started, with runs older and newer, skipped steps, a step name Bob doesn't know, rented steps packed into blocks, score charts, costs, a pipeline and a run written with a byte-order mark, files that aren't pipelines); can switch on now (Node reads these files on each call) |
| 4 | lab: the Lab page and the Playground | GET /api/lab, /api/lab/senses, /teach, /best, /plus (lab_view.rs) | ported, parity on lab-brains (brains made of experts, dense, with their own guesser, full size, a reader, files that aren't brains or are empty, a Lab-made brain; runs, recipes, own packs, scores, ladders, scans, the queue, the check after engine updates, taste-test pairs, before-and-after and safety results, attached readers, the teaching kit), the forge homes (senses), fresh, lab and lab-off; cut-over: the run list, the job, the queue and the full-size download are Node's memory (Rust gives Node's answer right after a start, with nothing running), and cardGB is the card Node's hardware scan found at start (Rust reads the settings only) |
| 4 | lab: Playground reads | GET /api/lab/context, /turbo, /watch (lab_view.rs) | ported, parity on the same homes; can switch on now (Node reads these files on each call) |
| 4 | lab: Forge tab | GET /api/lab/forge (lab-forge.js forgeView) | not started: it reads whether the rental key (the Forge key) is saved and the Forge's live run |
| 4 | lab: jobs | POST /api/lab/* (about 70: plan, start, stop, use, compare, write, build, set, challenge, ladder, forge, home, refusals, peek, step, pipeline, protocol, queue, mistakes, recheck, mypack, library, guard, learn, senses, full, diffusion, lessons, usage, estimate, recipes/apply, mode, engine, save, recipe) | not started (cut-over: one Lab job at a time, trial engines, llama-imatrix, llama-quantize, Bob's own cutter) |
| 4 | lab: Forge console | GET /api/lab/console, /api/lab/console/choices; POST /api/lab/console/{send,stop,clear,newchat,load,setup,decide,answer,button,allow,hold,tojob,usebob,rentals,rental/plan,rental/end,rental/endpod,rental/takeover} | not started (rented machines: never contacted in tests) |
| 4 | rent | GET /api/rent; POST /api/rent/{settings,find,price,add,edit,check,answer,stop,stop-leftover,remove,forget} (rental-routes.js) | not started (rented brains: never contacted in tests). GET /api/rent is cut-over: the running machines, the leftovers found at start, the Hire it approval and the cached ledger are Node's memory; it also needs the key lookup Node does (environment, ~/.config/bob/env on Mac and Linux, the Windows registry, the sealed key store) and the month's start in the computer's own time zone, which `Machine` does not carry yet |
| 4 | pictures | the picture engine behind the agent's picture tools (painter.rs: sd-server or sd-cli) | cut-over, not wired: sd-cli's and sd-server's command lines, the sd-server request body, the memory-saving flags for each card size (paintFlags), the output name and the made-file check are byte-identical to Node's in 39 cases (tests/painter_args.rs); left: running them (sd-server's start, idle unload, graphics-card headroom, restarts, the /sdcpp/v1 calls and their progress), ComfyUI, Now running's picture line |
| 4 | pictures: writes | POST /api/more-pictures | not started (settings write and a download) |
| 4 | bob-net | GET /api/share-brains, /share-brains/links, /share-brains/link-log, /share-brains/wifi, /bob-net/party, /net-overlay, /bob-net/cube, /bob-net/cards, /bob-net/tailnet, /bob-net/glance, /bob-net/carry-out, /bob-net/find, /bob-net/pair, /lend/hello, /lend/powers | not started |
| 4 | bob-net: writes | POST /api/share-brains, /share-brains/wifi, /net-chat/answer, /bob-net/cards, /bob-net/introduce, /bob-net/carry, /bob-net/carry-out, /bob-net/pair, /bob-net/answer, /lend/card, /lend/chat, /api/guest/jobs* (share-jobs.js) | not started (cut-over: other computers, never contacted in tests) |
| 4 | bob-net: files | GET /api/net-files, /api/bob-net/files/get, /bob-net/files/hash; POST /api/net-files/{send,pick,answer,stop,resume,forget}, /api/bob-net/files/{offer,offer-folder,said,stop} | not started |
| 4 | bob-net: pairing | /api/pair/hello, /pair/ask, /pair/status, /pair/finish (through the door only) | not started |
| 4 | everyday | /api/everyday/{today,seen,focus,profiles,spending}, /api/checkins, /api/routines, /api/users/switch, /api/digest/now, /api/weekly | not started |
| 4 | games | /api/games*, /api/adventure* (games.js, adventure.js) | not started |
| 4 | rooms | /api/telegram, /api/discord, /api/rooms/discord, /api/email-account, /api/coding-agents*, /api/claude-door | not started |
| 4 | refs | GET /api/refs (refs.rs) | ported, parity on 3 homes (PNG, JPEG upright, on its side and upside down with the EXIF note little- and big-endian, WebP of all three kinds, words, a cut-off file, a missing file, sizes kept in refs.json, a name with a leading slash, an empty name; a null entry and a name that isn't text, both 500 as in Node); can switch on now (Node reads the shelf on each call) |
| 4 | memory | GET /api/memory/text (memory.rs) | ported, parity on 2 memory homes (a file with a byte-order mark, Windows line ends, a byte that isn't UTF-8 and a zero byte; a scrambled file, 401 as Node answers while locked) and the fresh home (no file); cut-over: Node opens a scrambled file once the passcode was typed (the key is its memory), Rust never does |
| 4 | memory: more | /memory/sources, /memory/forget, /memory/recall, /api/fade, /api/amnesia, POST /api/memory/text, POST /api/refs* | not started (GET /api/memory/sources needs the housekeeper's chat summaries Node holds and the day in the computer's own time zone; GET /api/fade needs the chat history Node holds and the clock; GET /api/amnesia counts what Bob made, Node's made list) |
| 4 | safety | GET /api/lock/state, /api/lock, /api/quarantine, /api/no-internet (safety.rs) | ported, parity on 2 safety homes (a lock switched off with a passcode, the idle time past a day and encryption ticked; quarantine on with someone in it and more history than shown, a retired reviewer name on the clan roll; allowed sites of every shape; nothing set, a quarantine file of the wrong shapes and a reviewer with no name) and the fresh home; can switch on now (Node reads these files and settings on each call) |
| 4 | safety-live | GET /api/private-web, /api/trace-log (safety.rs) | ported, parity on the same 3 homes (log files rolled, live, kept and others beside them); cut-over: Private web's desktop and browser are the desktop window's (Electron), the monitoring log's recent turns are Node's memory (Rust gives what Node gives with no window and nothing logged yet) |
| 4 | safety: more | POST /api/lock, /lock/now, /lock/reset, /lock/spare/*, /api/spares, /api/secrets, /api/phone-access, /phone-access/firewall, /api/apps-door, /api/quarantine/*, POST /api/private-web, /api/no-internet, /api/trace-log, GET /api/trace-log/text, /api/net-log | not started: the writes; GET /api/lock/reset and /api/spares are Node's spare keys and other Bobs in memory, /api/secrets is the locked box (the system's key keeper), /api/phone-access asks the network and the firewall, /api/apps-door needs the door's key from config.json (a secret Rust leaves out of cfg) and the Tailscale addresses, /api/trace-log/text is plain text (raw bodies), /api/net-log is Node's memory |
| 4 | helpers | GET /api/howtos, /api/own-kit, /api/adventure/journey/trophies (helpers.rs) | ported, parity on 2 kit homes (how-tos live, on the shelf and past their 30 days, made tools live and shelved, trophies cleaned and kept; a null how-to and a trophies file that isn't a list); can switch on now (Node reads these files on each call) |
| 4 | prompts | GET /api/prompts, /api/honesty (helpers.rs) | ported, parity on 2 homes (saved prompts cleaned, named from their words, ids kept, repeated or made; honesty scores before and after ten answers, corrections over the answers, kinds of every shape; nothing saved); cut-over: canPick is whether Bob's own window has the file picker (Electron, Node's memory), and Node reads honesty.json once and keeps it in memory |
| 4 | helpers: more | POST /api/howtos, /api/own-kit, /api/prompts; /api/more-tools, /api/search-backup, /api/harness*, /api/crash*, /api/health, /api/quiet, /api/settings-undo, /api/chat/try, /api/guest, /api/gpu, /api/downloads | not started (GET /api/more-tools needs the locked store; /api/quiet and /api/harness need the computer's own time zone) |
| 4 | files | /api/file, /file/info, /file/peek, /file/doc, /file/pdf, /api/thumb, /api/song, /api/made, /api/home, /api/open, /api/clipboard, /api/save-as, /api/diagram/save, /api/help-bundle, /api/chats/share, /chats/look, /chats/bring-in, /api/open-at, /api/jobs/undo | not started |
| 4 | app | /api/backup*, /api/update/*, /api/quit, /api/uninstall, /api/watchdog/restart, /api/window-front, /api/window-bar, /api/activity, /api/wake, /api/stop-after, /api/gaming-lock, /api/pick-folder, /api/self-work/copy | not started |
| 4 | (other worker) | POST /api/settings, /api/models/*, /api/own-models*, /api/catalog-find, /api/catalog-added/*, /api/catalog/latest, /api/engines/*, /api/presets*, /api/setup/answer, the chat writes (/api/chat/*, /api/topics/*, /api/hk/*, /api/pin), offer_setup | the general write routes, ported in parallel |

## Settings (config.rs, settings.rs)

`Brain::cfg()` is src/config.js loadConfig, ported in `config.rs`: config.json, the folders Bob works out, and
inn/bob/settings.json laid over it the way Node does at start (readSaved, checkSettings, newDefaults, shareDefaults,
mergeSettings with every cleaner, the one-time moves to stock Qwen, to Hearing you without Ollama and to the Mercury
lamp, onlyBrainEngine, callMe, autostart, the Save folder). Rust never writes: where Node writes a one-time fix back
at start, the same result is worked out in memory on every read. Everything about the computer (system, user name,
home folder, memory, time zone, environment keys) comes from a `Machine`; tests pass a made-up one.

- Secrets stay out of cfg: every non-empty string under a field named passcode, password, token, key, apiKey,
  secret, botToken or doorKey (secret-box.js SECRET_FIELDS), in config.json and settings.json alike. keys.json is
  never read for its values: `config::key_saved` only says whether a key is there (HF_TOKEN, XAI_API_KEY), and a
  locked one counts as there.
- Not cleaned yet, passed on as saved: moreTools, presetList and rentals (their cleaners make random ids or parse
  web addresses). Nothing in GET /api/settings reads them.
- Not ported: formatCheck, a waiting restore (backup-apply.js), and cfg.catalogFile (a catalogue file named in
  config.json); the shipped list is `data/catalog.json`.
- The fixed tables Node builds its answers from (version, labels, voices, sessions, looks, switch lists, defaults)
  are generated from a Bob checkout into `data/bob-tables.json`, with `data/catalog.json`:
  `node brain/tools/bob-tables.mjs <bob>/app`. Run it again whenever Bob changes them, then record again.

### Runtime fields

GET /api/settings fields that come from Node's running state. Rust gives what Node gives while idle with nothing
running; they move to Rust's own state at cut-over.

| Field | Idle answer | Node's source |
|---|---|---|
| ownBarNow, trayHere | false | the desktop window (globalThis.bobWindow) |
| autostart | the Start-up folder shortcut | Electron's login item when Bob runs as the desktop app |
| readingSteps | by the card only | engine.recentPrompts (Auto looks at the last 3 prompts) |
| readingWhy | "" | engine.readingWhy |
| onBattery | null | batteryNow() |
| docIndex | null | the housekeeper's document index |
| netBobs, selfWork.bobNet | [], 0 | other Bobs on Bob-Net (brain.lenders) |
| gamingCardNow | null | engine.currentCard |
| engineUpdates.waiting | [] | engine updates queued by the engine keeper |
| memoryBanks.last | null | what the last message recalled |
| focusNow | { on: false } | a running focus timer |
| profiles.current and the current* fields | the owner ("main") | the person switched in |
| passcodeLock.open | false | the vault key held after the passcode is typed |
| computerLabRoom, openscadHere, platform, os, features, autostart | from `Machine` | the computer itself |

Not ported in the view: looks made on the character screen ("c:" ids) read as the default look's words.

## Brains, catalogue and setup (models.rs, catalog.rs, setup.rs, brains.rs, host.rs)

- GET /api/models: Node walks the model folders at every start and every 10 minutes and keeps the result in
  inn/bob/model-scan.json; Rust reads that file (or walks in memory when there is none), so `scannedAt` is ignored in
  parity. Node's GET also writes settings.json (sweepAdded drops catalogAdded ids that are done or removed); Rust works
  the same result out in memory and writes nothing. Removed catalogue entries stay listed while a role uses them.
- The shop's catalogue (shipped list, Lab-made brains from lab/made.json, catalog-latest.json, catalogAdded) is built
  once at Node's start; Rust builds it on every read, so it differs only after a file changes under a running Node.
- The engine table is generated from Bob's engines.js for each computer: `node brain/tools/engine-tables.mjs <bob>/app`
  writes `data/engines.json`. Run it again when Bob's engines change.
- /api/hardware takes processor, graphics card, memory and free disk from the `Machine`; tests pass made-up values.
- Not ported yet: Maestro's own model list (read as empty), Bob-Net rooms in roles (empty), keys kept in the Windows
  registry, Windows integrated-graphics reserved memory, free disk on Windows (null). Unproven in our lab, as we have
  yet to test, on Windows and Mac.
- Found while porting: status.rs `cloud` does not count keys saved in keys.json, so GET /api/status says cloud false
  where Node says true (the brains home leaves /api/status out until that is fixed).

Writes that stay Node's, and what each would take:

| Route | What it would take |
|---|---|
| POST /api/models/download, /cancel, /pause, /resume, /clear | the download manager: queue and retries, resume from pieces, Hugging Face sign-in and gated checks, sha256 checks, downloads.json, the engine installs it starts |
| POST /api/models/scan | the folder walk (ported, in memory) plus writing model-scan.json and telling the running engine |
| POST /api/models/role, /use | settings.json writes through the settings cleaners, and loading or swapping the brain in the running engine |
| POST /api/models/move, /remove | moving and deleting model files, rewriting picks and catalogAdded, freeing a loaded brain first |
| POST /api/catalog/latest | the signed fetch of the newest list, its checks (ported) and writing catalog-latest.json |
| POST /api/setup/answer | the first-run plan: equip choices, settings writes and the downloads they start |
| POST /api/presets, /api/presets/pick | settings.json presetList writes (clean_preset is ported) and chat-presets.json |
| POST /api/engines/back, /remove | swapping engine folders with their .previous copy and stopping the running engine |


## Brain placement, context, GUPPI, speed and engine releases (place.rs, speed.rs, releases.rs)

- What Bob's engine says about a brain is read as llamacpp.js reads it: the brain file found the way resolve() finds
  it (llamacpp.models, Bob's own copy of a catalogue brain, Ollama's manifest), its GGUF header (layers, the chat
  memory's numbers per token, what it was made for, whether it can be stretched), and the engine's `--help` for the
  chat memory types it has (kvCaps: 3-bit, 2-bit, Progressive Memory, Turbo's sharp start), asked once per engine
  file. With Ollama as the engine, the most a brain was made for comes from Ollama's /api/show. Room for a context is
  the `Machine`'s memory plus the card (cardGB). Node asks --help once per engine path and keeps Ollama's answer (even
  "unknown" while Ollama was down) until it restarts; Rust asks again when the engine file changes and asks Ollama on
  each call.
- Calibration results are <data>/lab/calibrate/<brain>.json (newest record first), GUPPI's profile
  <data>/conductor/pc-profile.json, matched against this computer (card, RAM, built-in graphics, Lamplight's build
  from the marker beside the engine). Speed history is speed-log.json, the speed tests speed-tests.json.
- Check this PC asks PowerShell (Windows only) and nvidia-smi through `Outside` (src/outside.rs), so tests pass their
  own answers. GET /api/engines/latest asks GitHub through the same `Outside`, with a connect timeout only (Node allows
  30 seconds in all); the real one uses curl, since Lightsmith has no TLS library. Where each engine comes from is
  generated from Bob's engines.js: `node brain/tools/engine-releases.mjs <bob>/app` writes `data/engine-releases.json`.
- Parity homes place, place-turbo and place-ollama hold brain files with real-shaped headers and no weights (dense and
  made of experts, hybrid ones that keep a chat memory in only some layers, quants from Q3 to Q8 and MXFP4, sizes up to
  22 GB as sparse files), written by `node brain/tools/place-fixtures.mjs`, and a stand-in llama-server that only
  prints --help. The room a context would need is compared; the room this computer has (and so whether it fits) is
  not, since it is the recording computer's RAM.
- Check this PC on Windows is unit-tested against Node's own answers for the same facts (memory slower than rated, an
  old NVIDIA driver, models on a hard drive, other apps on the card, Smart App Control); Rust reads the models drive
  and program names as Windows does (Node's tests on Linux read them with Linux paths). Unproven in our lab, as we have
  yet to test, on Windows and Mac.

Writes that stay Node's, and what each would take:

| Route | What it would take |
|---|---|
| POST /api/brain-place/calibrate | the Lab's job runner (one job at a time, steps, progress, stop, Gaming waits, asking before unloading a brain in use), a trial engine per try (lab-test.js startServer: --n-cpu-moe placements, reading steps, MTP, the hot-experts copy cache), one fixed question and one long prompt timed from llama-server's timings, the hot-experts trace and its profiles (hot-experts.js), GUPPI's test-results database rows, and writing lab/calibrate/<brain>.json |
| POST /api/brain-place/use | settings.json writes through the settings cleaners (brainPlace, hotExperts, hotExpertsCopy, readingFor, llamacpp.turbo) from the newest calibration (the reads are ported), then the engine picking them up at the next load |
| POST /api/brain-place/stop | stopping the Lab job when it is a calibration (the job runner above) |
| POST /api/guppi-cal/start | GUPPI's calibration job: the same Lab job runner and trial engines, waiting for the card to cool, nvidia-smi health reads (temperature, clocks, free memory), Windows' shared-memory counters for a spill, the RAM floor, three rounds per step, the safe cap and beat-Bob rule, seeding GUPPI's speeds file and writing pc-profile.json |
| POST /api/guppi-cal/stop | stopping the Lab job when it is GUPPI's calibration |
| POST /api/guppi-cal/forget | deleting pc-profile.json and telling the running engine to reload GUPPI's profile (guppiReload) |
| POST /api/speed-test | the running engine and agent: freeing the chat brain, waking it, two timed chat requests with the start prompt (first word, whole answer, words a second), the busy checks (turns, the queue) and writing speed-tests.json |

## Voice (voice.rs)

- GET /api/talk and GET /api/voice/samples read settings, keys.json (whether an xAI key is there, never its value),
  the voice files Get models put in, the workshop's ready.json and Python, the samples made here
  (<data>/voice-samples) and the samples shipped with Bob: cfg.voiceSamplesDir, else public/voice-samples beside the
  program (`Machine::app_dir`). Lightsmith's package has to carry Bob's shipped samples there before this group is
  switched on in the app; the parity homes name their own folder in config.json.
- What hearing and speaking start or send is built by `hear_plan` and `say_plan` (and `xai_hear`, `xai_say`) and
  checked against Bob's own functions in tests/voice_args.rs (tests/voice/node-voice.mjs runs them with execFile,
  spawn and fetch replaced; nothing starts and nothing leaves the computer). The processor count (whisper's `-t`,
  the ears' threads) and the temporary file names are passed in.
- Deliberate difference to make when the runners are written: Node gives Bob's own ears 90 seconds in all for one
  hearing (a brain call); Lightsmith's rule is a connect timeout only, with /health asked before the ears are called
  lost. whisper-cli's and Piper's 60-second limits are programs, not brain calls, and stay as Node has them.
- Node behaviour kept: a reply that is only code is read aloud as "(code)" (the code fence becomes those words before
  the empty check, so "Nothing to say." never comes from it); an unclosed code fence pairs its backticks with the next
  ones as inline code; links become "a link" only with something after "://". Chatterbox's label says
  "voices\bob.wav" with a backslash on every system. A sample made here counts as out of date only for Chatterbox,
  when bob.wav is newer.

## The Lab (lab.rs)

- The fixed lists come from Bob's source through `node brain/tools/rest-tables.mjs <bob>/app` (data/rest-tables.json:
  recipes, the Lab test's parts as usageOptions gives them with no lesson sets, the Challenges packs with their
  versions and classes, the Learn cards, Guard rails' demo and choices, the lessons). Run it again when Bob changes
  them, then record again.
- The brains the Lab can work on (labBrains) are the catalogue's chat, coding, vision, thinking, small and tiny
  brains found here, the Lab's own from lab/made.json, then the person's own brain files (ownModels), one per file.
  GET /api/lab shows each one's GGUF facts (lab_gguf.rs).
- The Forge (the model-lab folder) is config.json's forgeDir (trimmed), else model-lab or bob-model-lab in Bob's home,
  else model-lab beside the program. For Node that is Bob's source; for Lightsmith it is its own folder, so a Forge
  that only sits in Bob's source is found by Node and not by Rust. The parity homes name their Forge in config.json.
- Node behaviour kept: two Challenges score files for the same brain don't add up: the later file by name replaces the
  earlier one's row on the Brains page, whatever their dates (a speed-only file named after a full one leaves the
  brain with no scores). A score's version stamp must be a number ("2" counts as an old version). A step run with no
  start time sorts before every dated one (String(undefined) is compared). A lesson set's count counts lines that
  aren't blank, so a set written with Windows line ends counts the same. Lesson sets, score files and the done list
  are read with JSON.parse, so a file that starts with a byte-order mark counts as missing, except the Lessons done
  list, which drops the mark.

- The Lab's own GGUF reader is lab_gguf.rs (lab-gguf.js readGguf, brainFacts, readerFacts, tensorBytes,
  isExpertTensor; lab-measure.js inspect, cutSizes, fitWords): every setting with where it sits, every tensor's name,
  shape, type, place, room and bytes. tests/lab_gguf.rs compares it with Bob's own code on 19 fixture files written by
  the test (brains shaped like real ones stretched to their real size, readers, every value type, files that aren't
  brains or end too soon); tests/lab/node-gguf.mjs runs Bob's side. Node behaviour kept: general.file_type is named
  by its text, so a file type written as the text "1" reads as F16 but doesn't count as full size (that test is by
  number). A tensor with no sizes has NaN bytes (written as null) rather than its room. A brain whose reader file
  changes keeps its old senses until the brain file itself changes (the facts are cached by the brain file's time).
  An array's items are skipped, never kept: the value is { array: <count> }. A key that comes twice keeps the last
  value in the first one's place; keys that look like whole numbers would come first in Node's objects, which Rust
  doesn't copy (no brain has such keys). Read errors carry Node's words, including ENOENT and EACCES as fs gives them.

- GET /api/lab and the Playground pages (lab_view.rs) read each brain with the Lab's reader (inspect) and, for the
  context and speed pages, gguf.js too (engine/gguf.rs): the longest context, the chat memory's shape and the guesser
  counted only with its tensors. The fixed lists are rest-tables.json's labView. Node behaviour kept: a brain file the
  Lab can't read shows with its error and every field labBrains gave it (category, jobs, own), where a readable one
  shows only the Lab page's fields; an empty file says it "ends too soon". The speed page offers any of the person's
  own brains as a guesser for another (they all share the family "Your own"), a file that isn't a brain included, as
  long as it is a third of the size or less. A pack of one's own whose questions are text counts its letters; one
  whose questions are a number has no count and minutes null; one written with a byte-order mark is left out. A scan's
  time written as text ("100") counts as a number. The teaching kit's state counts a computer as able unless it is
  Linux on ARM (Android never comes up here). Repeated test asks count once, whatever their case. Before-and-after and
  safety results are looked up by the run's id made into a file name (slugOf), and a run counts for the safety check
  only with a brain file named. The Lab page's version is Bob's version label, from bob-tables.json. The lab-brains
  home's brain files are GGUF headers with every tensor named and sized and no weights, written by
  `node brain/tools/lab-fixtures.mjs` as "<name>.sparse-<bytes>" (stretched to their real size by the parity test).
- GET /api/lab/pipelines is lab-step-run.js pipelinesView with lab-pipelines.js (listPipelines, pipelineProgress,
  pipelineScores, packBlocks, blockDraft, protocolPipeline). Node behaviour kept: a step whose name Bob doesn't know is
  left out of the blocks, so the rented steps on either side of it are packed into one rental. A run counts for a step
  only when its place in the pipeline is a whole number (a place written as "2" never counts) and it ran that very
  step. A skipped step stays skipped unless its latest run is done, and a cost that isn't a number counts as 0. Run
  records and pipelines are read with a byte-order mark dropped (lab-runs.js and lab-pipelines.js do; GET
  /api/lab/runs now does the same). The whole protocol lists the steps the Forge has scripts for, so a home whose only
  Forge sits in Bob's source differs (see above); the parity homes name their Forge.

## Hands (hands.rs)

- GET /api/hands is hands.js handsView. The fixed lists (the Hands and their words per system, the hard limits, the
  Sort and rename tokens and samples, the connected-app presets) come from Bob's source through
  `node brain/tools/rest-tables.mjs <bob>/app`, and so do hands-run.js's command rules, which Bob doesn't export: the
  generator reads them from the file's text. `check_command` is the whole of checkCommand (programs never run, script
  hosts, sending programs, the text patterns run as JavaScript reads them, paths to secrets and to Bob's own settings,
  scripts read and checked, .bat arguments, cmd's switches), ready for run_command and recipes later.
- The usual folders in the home folder, the home folder as a connected app's working folder and the places uvx is
  looked for are the computer's own, asked through the `Machine`.
- mcp.js slug folds accents with NFKD; Rust has no Unicode normalization of its own, so the generator writes Node's
  decomposition of every character that holds a letter or digit (data/rest-tables.json, hands.nfkd).
- Deliberate difference: netGuard (selfTools and packs) is whether the Node running Bob accepts --allow-net; Lightsmith
  says false until it runs made tools itself. The parity test leaves both out.
- Node behaviour kept: a file job without steps (or a null one) among the newest 15 makes the whole page a 500 with
  the TypeError's words. A connected-app record that is null empties the list. A made tool's size adds up until the
  first file that can't be read. Recipes, the run log, the journal, the made tools and the connected apps are read with
  JSON.parse, so a byte-order mark makes them empty; the tool packs' list drops the mark. Node's GET also clears made
  tools past their 30 days on the shelf and opens the locked store for the apps' keys (writes); Rust only reads, and
  its answer is the same since the view lists neither.

## Bob's own kit (helpers.rs)

- GET /api/howtos is howtos.js list, GET /api/own-kit is own-kit.js ownKitView (the made tools come from hands.rs
  `list_tools`, live or on the shelf) and GET /api/adventure/journey/trophies is adventure-journey.js loadTrophies with
  journey-rules.js cleanTrophy. The keep times, the most kept and the trophy shapes and styles come from Bob's source
  through rest-tables.mjs.
- Node behaviour kept: a how-to that is null makes both pages a 500 with the TypeError's words. A shelved how-to
  without steps does the same on Own kit. How-tos are read with JSON.parse (a byte-order mark empties them); the
  trophies file drops the mark. A trophy keeps its first copy and its duplicates alike (ids are not made unique).
- Node's GETs also write: they clear how-tos and made tools past their 30 days on the shelf. Rust leaves those out
  of the answer without touching the files, so the answer is the same.
- GET /api/prompts is prompts.js promptsView with prompt-words.js cleanList; GET /api/honesty is honesty-score.js
  HonestyScores view. Node behaviour kept: a prompt with a missing or repeated id gets a new one from the clock and
  two random characters on every read (it is only written when the list changes), so the id changes from one look to
  the next. A text kinds record counts each of its characters as a kind, and the most frequent kind names only the
  ten Bob knows ("was corrected" for the rest).

## The reference shelf (refs.rs)

- GET /api/refs is refs.js RefShelf list, each entry with info and its address. `image_info` is imageinfo.js: the
  size and turn from a PNG's header, a JPEG's markers and its EXIF orientation (width and height swapped for turns
  5 to 8), and the three WebP kinds, read from the file's first 256 KB; anything it can't read is 0 by 0, upright.
- Node behaviour kept: an entry with a width and a turn keeps them as written (and no height when it has none), even
  when the picture says otherwise. A null entry, or one whose file isn't text, makes the whole shelf a 500 with
  Node's words. Node also writes a size it had to read into refs.json and makes the references folder while
  answering; Rust only reads, so it reads the picture again next time and answers the same.

## Safety pages (safety.rs)

- GET /api/lock and /api/lock/state are lock.js lockView and server.js's own answer; Rust answers only while the lock is
  off (`Brain::may_answer`), so open is false and here 0. GET /api/quarantine is quarantine.js quarantineView with
  clan.js copyName for the reviewer, GET /api/no-internet noInternetView, GET /api/private-web privateWebView and GET
  /api/trace-log traceLogView. The fixed lists (the triggers, what No internet stops and keeps, the log sizes, the clan's
  names) come from Bob's source through rest-tables.mjs; clan.js's last list of names is read from its text.
- Node behaviour kept: GET /api/quarantine names a new reviewer the first time and writes the name to the clan roll
  (inn/bob/clan.json) while answering; Rust works out the same name from the roll and writes nothing, so it gives the
  same name on every call. A reviewer on the roll with no name leaves reviewer out of the answer. A roll without a list
  of copies makes the page a 500 with Node's TypeError. A lock switched off still says passcodeSet when a passcode is
  kept, and an idle time written as text counts ("2000.5" is a day at most, 1440). A Private web route keeps the case
  it was typed in ("SOCKS5h://...") and loses one trailing slash. Log files are counted by their names.

## Pictures (painter.rs)

- What Bob's own painter starts is built by `cli_args` (sd-cli, one picture or clip) and `server_args` with
  `server_exe` (sd-server, the usual route), and what sd-server's /sdcpp/v1/img_gen or vid_gen gets by
  `request_for`; tests/painter_args.rs checks them, `paint_flags`, `painting_available`, `frames_for` and
  `check_output` against Bob's own functions (tests/painter/node-painter.mjs runs them with spawn replaced; nothing
  starts and nothing leaves the computer). The seed, the day and the random id are passed in.
- "A matched setting failed once" (tuning.js fitBroken) is Node's memory until a restart; here it is an argument.
- Node behaviour kept: hand-set extraArgs go to sd-cli as written, so a video model with "-M vid_gen" among them
  gets that pair twice (sd-server's line drops them). A start picture's strength is kept within 0.1 and 0.95, and 0
  or text that isn't a number means 0.6. Every picture is named after the day and a random id, and sd-cli's result
  is the newest file in the pictures folder that starts with that name. The small-card fit keeps a clipOnCpu that
  is set but not true or false as written (only its truth counts). sd-server's submit has a 30-second limit; it is
  a program's queue, not a brain call, and stays as Node has it.

## Running it (off by default)

`LIGHTSMITH_CORE=1` makes the window start Node on a port of its own (BOB_PORT) and bob-core on Bob's usual port in
front of it, with `--brain-own-port` (Node trusts only its own port as "this computer", so bob-core passes Host,
Origin and Referer on with Node's port, and Location back). Add groups with `BOB_CORE_RUST`, for example
`BOB_CORE_RUST=chats`. While it is on, phones and other computers with remote access reach Node on the inner port.
With `agent`, the Rust brain starts Lamplight itself; `--agent-engine PORT` (BOB_CORE_AGENT_ENGINE) points it at a
model server already running on 127.0.0.1 instead (the front-door test uses that with the fake model server). The free
memory the turn note shows is read as Bob reads it: BOB_FREE_MEM_GB when set (tests), else MemAvailable on Linux,
GlobalMemoryStatusEx on Windows, and vm_stat's free + inactive + speculative + purgeable pages on a Mac. The Windows
and Mac readers are unproven in our lab, as we have yet to test them on those computers beyond the kit runners.

Known: one live parity run (BOB_APP set, two Node-backed tests at once, first build on a busy machine) failed once and
didn't repeat in 11 runs, so its message wasn't kept. The likely cause is Node's first walk of the model folders racing
GET /api/models (the brains homes call it late for this reason). Runs against the recorded answers are not affected.
