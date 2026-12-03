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

The writes to chats are ported in group "chat-writes" (below) and switch on only at the cut-over, since Node would
not see a change made to a chat it holds in memory.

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
| 3 | agent: live loop | POST /api/chat, /api/approve, /api/stop, /api/events, GET /api/queue and POST /api/queue/{cancel,retry,pause,resume,move,remove,clear}, GET /api/turn-changes, POST /api/turn-undo (src/agent/live.rs, stream.rs, run_tools.rs, file_tools.rs, together.rs, stop_words.rs, handoff.rs, turn_changes.rs, chats.rs, self_help.rs) | cut-over: 74 recordings replayed live with the same requests, turn events, saved chat, older file and Undo records (tests/live.rs: every Effort and a mix of them in one chat, the core tools, write_file and edit_file with their diff cards, Allow all, the combined card with some steps ticked, reminders, search_files, show_made, offer_setup for a setting and for something to download, bob_help, Stop on a card and mid-reply, Pause and Resume, stop, wait and wrap words, Undo, history trimming, jobs picked up from the last run, a slow healthy server), with queue.json, the queue events, the status line and the wake after a job as Node's; left: park for Gaming, mid-job messages and the rest in MAP.md |
| 4 | models | GET /api/models, /api/roles, /api/hardware, /api/models/caps, /api/idle, /api/presets, /api/cloud | ported, parity on 2 brain homes (brains, brains-ollama) and every older home. /api/models and /api/idle are cut-over (Node's downloads, last folder scan, quiet time); /api/roles, /api/models/caps, /api/presets, /api/cloud and /api/hardware read only files, Ollama and the `Machine`, so they can switch on now |
| 4 | catalog | GET /api/catalog/latest | ported, parity-tested; cut-over: checkedAt, ok and why are the last check this brain made while it runs (Check now, POST /api/catalog/latest in model-writes); before one, the never-checked answer. Node's daily check stays Node's |
| 4 | setup | GET /api/engines/check, /api/capabilities | ported, parity-tested; can switch on now (they read files and run `<engine> --help`). Bob has no GET /api/setup routes |
| 4 | ctx | GET /api/brain-ctx | ported, parity on 3 place homes; can switch on now (reads the brain files' headers, the engine's --help, Ollama and the `Machine`) |
| 4 | place | GET /api/brain-place, /api/guppi-cal | ported, parity on 3 place homes; cut-over: job, busy and run are Node's Lab job in memory (Rust gives nothing running) |
| 4 | speed | GET /api/speed-test, /api/pc-check | ported, parity on 3 place homes, Check this PC's Windows facts unit-tested; cut-over: running is Node's brain.speedTesting, and Check this PC leaves Node's own engine and painter (by process id) out of the other apps on the card |
| 4 | speed-log | GET /api/speed-log | ported, parity on 3 place homes; can switch on now (reads speed-log.json) |
| 4 | releases | GET /api/engines/latest | ported; parity on the answers made before GitHub is asked (no such engine, no build for this computer), the GitHub part unit-tested with a fake; can switch on now |
| 5 | chat-writes | POST /api/chat/msg-edit, /api/chat/msg-delete, /api/chat/redo, /api/chat/clear, /api/pins, /api/pin, /api/topics/{rename,edit,pin,fade,merge,move,accept}, GET /api/chats/save (Markdown and JSON); fading in delete mode (the desk's minute timer) | cut-over: 47 calls on the chat-writes home, each write compared with Node by its answer and the files it changed (tests/parity.rs); the sweep unit-tested |
| 5 | settings-writes | POST /api/settings, /api/settings-undo | cut-over: 109 calls on the settings-writes home and 10 on settings-undo, each answer and the files it changed compared with Node (below) |
| 5 | model-writes | POST /api/models/{role,use,cancel,pause,resume,move,remove,clear,download,scan}, /api/catalog/latest, /api/presets, /api/presets/pick | cut-over: 53 calls on the model-writes home, each answer and the files it changed compared with Node; real downloads in tests/downloads.rs against a fake server on this computer |
| 6 | write inventory | every other POST outside Lab, hands, voice, pictures and Bob-Net (listed by area under "Write routes still Node's") | not started |
| 4 | the rest | Lab, hands, voice, pictures, Bob-Net, ... | not started |

## Writes (cut-over groups)

A write is ported with parity on its answer and on the files it leaves: tests/parity.rs takes every file of the home
copy before and after each call that isn't a GET, on Node's copy and on Rust's, and compares what was made, changed or
deleted (`files` in the recordings). The temp folder reads <HOME>; a time the call stamped (milliseconds, an ISO time
or a saved chat's "2026-11-11 09:30", within a day of the call) reads <NOW>, in answers too; a new message id (eight
random hex digits not in the home already) reads <NEWID>. `ignoreFiles` in cases.json lists the files left out, each
with its reason: the logbook (inn/logbook.md), which no Rust route writes yet. Node's start-up walk of the model
folders writes inn/bob/model-scan.json when it ends, so the harness waits for that file to be fresh and whole before the
first call (`wait_for_first_scan`); the file is compared like any other. A call written "POST!web-search /api/..." sends
x-bob-privacy-ok: web-search, as the page does once a privacy card is confirmed. Files are written as Node
writes them (saving.rs: compact or spaced JSON as JSON.stringify gives it, whole, through a temp file).

Settings writes go through `config::Settings`: settings.json as Node leaves it once started (its one-time fixes worked
out again from the file, as for reading), the change cleaned (config.js clean) and merged key by key (saveSettings)
or saved whole (replaceSettings), written with two spaces, and laid over cfg the same way.

**chat-writes** (chat_writes.rs). Lightsmith keeps no chat in memory: a change reads the chat's file, changes it and
saves it as saveSession does (stamped, trimmed to historyKeep, compact). "Bob is still on this chat" asks the desk
(`Desk::chat_has`), as redo.js chatBusy, compactChat and clearChat ask brain.turns and the queue. The events (msg-edited,
rewound, chat-cleared, chat-faded) go out on the desk's stream when the desk is running. Node behaviour kept:

- Saving a chat stamps every message without an id or time, so an edit or delete in a chat gives ids to old messages
  that had none (random ones, as Node's).
- Deleting your message takes everything up to your next message with it, tool steps included; deleting Bob's message
  that also called a tool keeps the call and drops only his words, his media and the edit marks.
- Topics are saved as { topics, cursors } only: anything else in topics.json goes at the first change. Moving or
  dropping messages gives every topic a `spans` list, empty or not.
- housekeeping.json is saved with pins, kept, lastScan, lastAsk and lastRun only, one space.
- Clear chat "for good" also takes the chat's messages out of every topic and its topic cursor; plain Clear writes the
  cleared time into sessions-cleared.json.
- An export's file name drops every character outside A-Z, a-z, 0-9 and " _.,'()-". Node first splits accented
  letters (NFKD), so "café" keeps its "e" there and loses the letter here; unproven in our lab, as we have yet to test
  more than ASCII titles. Times in an export are UTC only (another time zone answers 501); PDF answers 501.
- Fading in delete mode runs once a minute on its own thread while the desk runs (the agent group), skipping a chat
  Bob is working in, as sweepAll does.

**settings-writes** (settings_write.rs, settings_undo.rs): POST /api/settings, every key in Node's order, each saved
as Node saves it and answered with the field Node gives back (read from the settings view after the last change, which
gives the same value), and POST /api/settings-undo (Put it back). 109 calls on the settings-writes home (a copy of
"many", with its odd saved values) and 10 on settings-undo compare the answer and the files after each. A folder in a
call's body is written <HOME>/..., the home copy it is sent to. Node behaviour kept:

- Turning on web search or a cloud helper answers 428 with the privacy card (privacy-services.js, the cards copied
  into bob-tables.json) until the change comes again with x-bob-privacy-ok naming it; bob-core passes that header to
  the brain as `Call::privacy_ok`. Node asks this before the "only on this computer" check, and so does Rust.
- Word settings for Qwen (qwenPresets) clear Node's own copy first but merge into the file, so presets left out of a
  change come back at the next start. Rust reads the file, so it shows the merged presets straight away; the test
  sends every saved preset again to compare the two.
- Picking a name (callMe) sets userName in memory only: the name, or the Windows name when emptied.
- A project list with a folder that isn't there saves nothing and answers projectError with the projects as they were.
- tts.voice is answered only when one is saved (Node's undefined), unlike GET /api/settings, which gives the default.
- autostart: the Start-up shortcut older builds made (APPDATA's Startup\Bob.lnk) is deleted either way; turning it
  on answers 409 "works when Bob runs as Bob.exe" (Bob.exe's login item, the Lightsmith shell's), before anything
  later in the change is saved, as Node's throw does.
- saveDir is checked as saveDirProblem does (missing, a file, a whole drive, Bob's own folders, a test file written
  and deleted) and saved whole (replaceSettings) with the last ten folders used.
- session: Node saves the new session before setSession reads where it came from, so a pick from Settings never gets
  the Gaming aside (sleepySwitch sees the same session on both sides). An unknown id is saved as given, then answers
  the current session (Normal). The queue is saved either way (queue.json, as saveQueue writes it): by the chat desk
  when Rust runs the chats, else read and written back as Node's loadQueue and saveQueue leave it. Node also unloads
  its brains when nothing runs; Lightsmith's engine loads the session's brain with the next job.
- Settings undo (settingsUndo, turned on from the Health page): every change through config::Settings, from any
  route, is recorded as config.js tellWatcher does (keys compared as JSON.stringify compares them, so key order
  counts; the same keys again within a minute fold into one line, which goes when they are back where they were).
  Put it back saves the old values whole and is not recorded itself.
- notesFolders answers each folder with missing and vault; housekeeping folders are refused as folderRefusal says
  (a system folder, Bob's own, the whole home folder, one that isn't there).

What only a running part of Node does after a save is not done, and needs nothing on disk: the housekeeper filling
memory and document vectors (memoryRecall, docMeaning on) and watching documents (docFresh, notesFolders), the
engine's memory modes (brainMode, ollamaKeepAlive, quickOnCpu), the idle check (autoSession), the queue's pump
(chatWhileBusy), the second download slot (downloads), the battery look and the one-minute test on a new card
(laptopMode, newCardTest: card-seen.json is written as cardCheck writes it), the engine keeper's check
(engineUpdates turned on: Settings, Engines asks GET /api/engines/latest). Turned off, the document switches delete
the meaning index (doc-index.json), the tool record goes (tool-record.jsonl), and toolLearningForget deletes
tool-learning.json. Turning catalogUpdates on fetches the newest brain list through `Outside` as POST
/api/catalog/latest does (the parity homes never turn it on, as Node would ask GitHub; unit-tested with a fake);
a list that isn't JSON says so in Lightsmith's words, not V8's.

sandboxCode on answers sandboxWhy ("The sandbox doesn't hold on this replicant matrix (Lightsmith has no sandbox for
code yet), so this stays off.") and saves nothing: Node's sandbox is its own permission model (selftools.js
sandboxHolds runs a probe tool under node --permission). Off saves as Node does.

What Node then hands to its window (tray, lookIcon, ownBar, style, look and the tray dot through applyWindowState,
the focus timer stopped by focusTimer false) is the Lightsmith shell's, as are the engine's own reactions (perWordSent
cleared by expertsPerWord, the tool-set cache cleared by toolSets, the chat-file import dropped by chatFiles false).
Looks made on the character screen ("c:" ids) are worded as public/avatars.js words them (bob-tables.json keeps
Node's words for a set of them as the unit test's answers).

**model-writes** (model_writes.rs): POST /api/models/role, /use, /cancel, /pause, /resume, /move, /remove, /clear,
/download, and POST /api/presets, /api/presets/pick, /api/catalog/latest (Check now: the newest brain list read from
GitHub through `Outside` with a connect timeout only, checked as catalog-update.js checks it and kept in
catalog-latest.json; unit-tested with a fake, never in parity). 53 calls on the model-writes home (a copy of "brains") compare
the answer, settings.json, downloads.json and chat-presets.json after each. Real downloads (shop.rs) are tested in
tests/downloads.rs against a fake Hugging Face on this computer (one stream, pieces, a server that ignores ranges,
Pause and Resume from the kept .part, Cancel, a damaged file, a hiccup and its retry), never the internet: Node only
downloads over https from Hugging Face, ModelScope and GitHub, so it can't be pointed at the fake. Node behaviour kept:

- downloads.json is Node's list as loadDownloads leaves it at start: an unfinished download is paused ("Bob was
  closed while this was downloading"), finished ones older than a week are dropped, and the first change writes all
  of that back, one space. From then on the list is the shop's, held while this brain runs (Node's this.dl), and
  GET /api/models shows the running downloads' progress from it. Cancel deletes the half-done .part file and its
  pieces note, as dropParts does.
- A download runs as ModelShop.startDownload does: up to two at once (downloads.concurrent), each file asked for its
  size and checksum first (HEAD, following same-site redirects; Hugging Face's file list when they disagree with the
  pin), the disk checked (1.05 times the size), then fetched in one stream (resumed with a Range from the .part,
  re-hashed first; started again when the server ignores the range) or in 4 or 8 pieces at once for a file from
  256 MB (downloads.pieces, on at 4 by default; a pieces note beside the .part keeps how far each got), checked
  against its pinned size and sha256 and moved into place, then noted in brain-files.json and model-scan.json. A
  network hiccup is tried again after about 15 seconds and a minute; a damaged file, a broken link or a full disk is
  not. Two minutes with nothing coming stops it (hang-guard.js quietGuard); there is no whole-request timeout, and
  the HEAD and file-list asks have a connect timeout only (Node allows each 30 seconds).
- The answer to Download is the first download's progress as Node gives it: phase "links" and its file count,
  since Node looks the links up before its first wait.
- Not ported, answered 501 before anything is added: an engine (engines.js installEngine), a pull through Ollama
  (Ollama as the engine), a brain that needs a Hugging Face account (its key is in the locked secrets), ACE-Step's
  checkpoints, the equip plan (equip) and a chat job waiting for its download (thenJob). Resume answers 501 for one
  of these. One already queued when the shop starts stays queued; an equip plan Node left (equip-plan.json) is not
  applied when a download ends.
- Maestro's models are asked over plain HTTP on this computer only (maestro.url in config.json; settings.json never
  keeps it) while Maestro is switched on, with a connect timeout and a five-second wait for each read (Node allows
  five seconds in all); a Maestro pick is checked against them. Chatterbox is picked once the voice workshop has it.
- POST /api/models/scan walks the model folders as models.js scan does and writes inn/bob/model-scan.json
  ({at, files}, one space), answering `found`, the number of files. It tells no engine.
- A video pick saves maestro.video '' before it checks the model, so a refused pick still changes settings.json.
- A brain picked for a job notes its file for Bob's engine (llamacpp.models) and answers needsEngine "llamacpp" when
  that engine isn't the one in use; Bob never switches engines by himself.
- The preset list is saved whole and cleaned as Node's clean() does (cleanPresetList: every field written out, a
  doubled id given a new random one); config.rs now cleans presetList too.
- tests/parity.rs refuses a write sent twice the same way in one home (answers are kept by call); the second gets
  a field to tell it apart.

Not ported, so not in ROUTES (Node keeps answering them while it runs): POST /api/chat/compact (Sum up and carry on:
its summary asks the housekeeping brain), /api/topics/forget and /api/hk/scan, tidy and run (they send files to the
Recycle Bin or Trash, recycle.js), /api/chat/try, /api/chat/save-test, /api/chats/share, look and bring-in, and the
`redo` field of POST /api/chat that follows Try again (the agent still refuses it by name).

What the next of these would take, as found while reading them (Bob 4ac3ae6):

- /api/topics/forget (housekeeping.js forget, forgetPreview, redact): the topic store is in chat_writes.rs already.
  Still needed: the chat's older part (sessions/<id>.older.json) and its summary reset (writeSummary), a copy of each
  chat before it changes in tidy-backups/"<name> (before forgetting YYYY-MM-DD-HH-MM).json" thrown away at once
  (backupToBin), recycle.js itself (own trash folder inn/bob/trash/<date> off Windows, the Recycle Bin through
  PowerShell on Windows, the desktop Trash only when recycleBin is set; decided from the `Machine`'s platform, never
  the real one, so tests can't reach a real Recycle Bin), and for mode "all" the memory file through the vault with
  its backup (backupMemory) and the memory change log (vault.js logMemoryChange). Deterministic, so parity can cover it.
- /api/hk/scan and /api/hk/tidy: housekeeping.js scan (old chats, pictures, references, the extra folders, with the
  pins and kept lists in housekeeping.json and hk-settings.js ages), the items held in memory between the two calls,
  and tidy's choices through recycle.js. Deterministic apart from file times.
- /api/hk/run and /api/chat/compact: the housekeeping brain (hk-runs.js, a job in Tasks with its own model) writing
  summaries and notes; parity would need the fake model server, as tests/live.rs has.
- /api/setup/answer (brain-setup-offers.js answerSetup): the desk keeps only the switch names it offered, not the
  cards by id with their job (SetupOffers); a press also needs carryOnNow on the queue, saveHands, the folder card
  (offerFolder, not ported), and for a download plan the equip plan (planEquip, applyEquip) and waitForDownload. The
  card's id is random and made inside an agent turn, so its cases belong in tests/live.rs, not parity.

### Write routes still Node's (inventory)

Every POST, PUT and DELETE route in server.js and the route modules it loads (Bob 4ac3ae6), found by searching them
for a write method beside a path, less what the cut-over groups above answer. Lab, hands, voice, pictures and Bob-Net
are left to their own port (/api/lab/*, /api/hands/*, /api/speak, /api/talk*, /api/transcribe, /api/voice/*,
/api/more-pictures, /api/bob-net/*, /api/net-chat/answer, /api/lend/*, /api/net-files*, /api/share-brains*,
/api/guest/jobs). A route here that also answers GET keeps its GET where a read group has it.

| Area | Routes | What it would take |
|---|---|---|
| Chats | /api/chat/compact, /api/chat/try, /api/chat/save-test, /api/chats/share, /api/chats/look, /api/chats/bring-in, /api/topics/forget, /api/hk/scan, /api/hk/tidy, /api/hk/run, /api/fade, /api/amnesia | the housekeeping brain's summary, the Recycle Bin (recycle.js), share links, importing other apps' chats, the fade switch's sweep settings |
| Jobs and the agent | /api/stop-after, /api/jobs/undo, /api/wake, /api/activity, /api/open-at, /api/setup/answer, /api/coding-agents, /api/coding-agents/ask, /api/coding-agents/hook, /api/prompts, /api/checkins | the desk's Stop after, undoing a finished job's files, waking the brain, the first-run plan and the download it starts, coding agents outside Bob, the / menu's saved prompts, check-ins |
| Memory and documents | /api/memory/forget, /api/memory/recall, /api/memory/text, /api/digest/now, /api/howtos/answer, /api/howtos/edit, /api/howtos/delete, /api/own-kit/delete, /api/own-kit/restore, /api/own-kit/purge, /api/refs, /api/refs/update, /api/refs/delete, /api/refs/upright, /api/save-as, /api/diagram/save | memory files and their vectors, the weekly digest, how-tos and Bob's own kit (with their shelf), attached files, Save as through FFmpeg |
| Harness switches | /api/harness, /api/harness/clear, /api/harness/show, /api/quiet, /api/weekly, /api/guest, /api/crash/report | harness.js records, clearing Settings undo's list, quiet hours, the weekly report, guest chats, crash reports |
| Settings and this computer | /api/everyday/spending, /api/everyday/seen, /api/everyday/focus, /api/everyday/profiles, /api/users/switch, /api/lock, /api/lock/now, /api/lock/reset, /api/spares, /api/secrets, /api/backup, /api/backup/save, /api/backup/now, /api/backup/restore, /api/backup/pick, /api/backup/browse, /api/backup/restart, /api/self-work/copy, /api/more-tools, /api/search-backup, /api/private-web, /api/trace-log, /api/quarantine/release, /api/quarantine/settings, /api/email-account, /api/telegram, /api/discord, /api/gaming-lock, /api/pick-folder, /api/clipboard, /api/open, /api/home, /api/file/info, /api/phone-access, /api/phone-access/firewall, /api/apps-door, /api/pair/*, /login, /unlock | the passcode lock and the vault key, people's profiles, the locked secrets store, backups (zip, restore, restart), git for repositories, the privacy cards for outside services, Telegram and Discord, folder and file pickers and the system's open, the firewall rule for phones, pairing |
| The app itself | /api/window-front, /api/window-bar, /api/watchdog/restart, /api/update/start, /api/update/restart, /api/uninstall, /api/quit | the Lightsmith shell (window, updates, quitting), not the brain |
| Brains and engines | /api/models/download of an engine, /api/catalog-find, /api/catalog-added/look, /api/catalog-added/add, /api/engines/back, /api/engines/remove, /api/own-models, /api/own-models/pick, /api/own-models/inspect, /api/own-models/remove, /api/speed-test, /api/brain-place/*, /api/guppi-cal/*, /api/rent/* | engine installs, Hugging Face search, engine folders, brain files picked by hand, the running engine (speed test, calibration), rented machines (rental.js) |
| Games | /api/adventure/*, /api/games/* | the adventure and word games with their saved stories |

## Settings (config.rs, settings.rs)

`Brain::cfg()` is src/config.js loadConfig, ported in `config.rs`: config.json, the folders Bob works out, and
inn/bob/settings.json laid over it the way Node does at start (readSaved, checkSettings, newDefaults, shareDefaults,
mergeSettings with every cleaner, the one-time moves to stock Qwen, to Hearing you without Ollama and to the Mercury
lamp, onlyBrainEngine, callMe, autostart, the Save folder). Reads never write: where Node writes a one-time fix back
at start, the same result is worked out in memory on every read (the write routes write it with their change). Everything about the computer (system, user name,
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

Looks made on the character screen ("c:" ids) are worded as public/avatars.js words them.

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
- Not ported yet: Bob-Net rooms in roles (empty), keys kept in the Windows
  registry, Windows integrated-graphics reserved memory, free disk on Windows (null). Unproven in our lab, as we have
  yet to test, on Windows and Mac.
- Found while porting: status.rs `cloud` does not count keys saved in keys.json, so GET /api/status says cloud false
  where Node says true (the brains home leaves /api/status out until that is fixed).

Writes that stay Node's, and what each would take:

| Route | What it would take |
|---|---|
| POST /api/models/download of an engine, a pull through Ollama, a brain behind a Hugging Face account, with equip or thenJob | engines.js installEngine (unpacking, stopping llama-server), Ollama's /api/pull stream, reading HF_TOKEN from the locked secrets (signedFetch), the equip plan (planEquip, applyEquip and server.js equipHook) and waitForDownload on the chat queue. Model downloads themselves are ported (shop.rs) |
| POST /api/setup/answer | the first-run plan: equip choices, settings writes and the downloads they start |
| POST /api/engines/back, /remove | swapping engine folders with their .previous copy and stopping the running engine |

POST /api/models/move and /remove change the download list (moveDownload, removeDownload), not model files.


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
The harness now waits for that walk's model-scan.json before the first call, which should close this race; unproven
in our lab, as we have yet to test it over many runs.
