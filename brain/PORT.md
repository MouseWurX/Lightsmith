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
- Raw bodies: `Call` carries the request's own bytes (`raw`) and Content-Type, `Reply::bytes` an answer that isn't
  JSON (its bytes, type and headers: send()'s cache-control and nosniff, or a writeHead of its own with
  Content-Disposition). bob-core lets in the content types Node's guard.js does (JSON, plain bytes, audio, pictures).
  The parity test compares a raw answer's status, content type, Content-Disposition and bytes (as text with the temp
  folder as <HOME>, or base64); a case sends a file of the home with `POST /api/x @<content type>:<file>`.
  Deliberate difference: Node packs text answers of 1 KB or more with gzip when the browser asks (pack-send.js);
  bob-core sends them unpacked.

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
Saving a chat as a file (GET /api/chats/save) only reads the files and is ported in group "chats" (chat_export.rs).

## Order and state

| Step | Group | Routes | State |
|---|---|---|---|
| 1 | history | GET /api/history | ported, parity-tested (cut-over: Node answers from memory, the file lags a running turn) |
| 1 | chats | GET /api/chats, /api/topics, /api/topics/messages, /api/search, /api/pins | ported, parity-tested (can switch on now: Node reads these from the files too) |
| 1 | settings | GET /api/settings | ported, parity on 3 homes (runtime fields: cut-over; see below) |
| 1 | status | GET /api/status, /api/brain | cut-over: parity on idle homes (fresh, status-coding, status-gaming); Ollama asked live, picture engine and queue as never started |
| 2 | engine | Lamplight start/stop, health, model load | cut-over: command line and Lamplight keys match Node on 16 starts and 6 engine picks (tests/engine_args.rs), start/health/stop/crash restart against a fake server (tests/engine_life.rs); beside role, shared graphics, step fit, hot experts and Bob-Net spread not yet ported |
| 3 | agent | POST /api/chat, /api/approve, /api/stop, GET /api/events: the agent loop, tools, Effort workflows | cut-over, wired: `--rust agent` sends the three POSTs to the Rust desk and bob-core streams /api/events itself (one frame per event, Bob's state and the waiting cards first, the 20 s beat, a closed window dropped); core/tests/agent.rs runs a turn through the front door against the fake model server |
| 3 | agent: requests | the /v1/chat/completions bodies of a turn, every Effort (src/agent, MAP.md) | ported for a default home: 170 requests in 60 recorded cases byte-identical, 7 more Max steps deliberately without thinking, 17 cases replayed only live (tests/prompts.rs); unported settings refused by name |
| 3 | agent: live loop | POST /api/chat, /api/approve, /api/stop, /api/events, GET /api/queue and POST /api/queue/{cancel,retry,pause,resume,move,remove,clear}, GET /api/turn-changes, POST /api/turn-undo, POST /api/setup/answer (src/agent/live.rs, stream.rs, run_tools.rs, file_tools.rs, together.rs, stop_words.rs, handoff.rs, turn_changes.rs, chats.rs, self_help.rs) | cut-over: 78 recordings replayed live with the same requests, turn events, saved chat, older file and Undo records (tests/live.rs: every Effort and a mix of them in one chat, the core tools, write_file and edit_file with their diff cards, Allow all, the combined card with some steps ticked, reminders, search_files, show_made, offer_setup for a setting and for something to download, bob_help, Stop on a card and mid-reply, Pause and Resume, stop, wait and wrap words, Undo, history trimming, jobs picked up from the last run, a slow healthy server, Sum up and carry on, Tidy up now, a Set it up card answered), with queue.json, the queue events, the status line, the wake after a job and every logbook line the turn adds as Node's; left: park for Gaming, mid-job messages and the rest in MAP.md |
| 4 | models | GET /api/models, /api/roles, /api/hardware, /api/models/caps, /api/idle, /api/presets, /api/cloud | ported, parity on 2 brain homes (brains, brains-ollama) and every older home. /api/models and /api/idle are cut-over (Node's downloads, last folder scan, quiet time); /api/roles, /api/models/caps, /api/presets, /api/cloud and /api/hardware read only files, Ollama and the `Machine`, so they can switch on now |
| 4 | catalog | GET /api/catalog/latest | ported, parity-tested; cut-over: checkedAt, ok and why are the last check this brain made while it runs (Check now, POST /api/catalog/latest in model-writes); before one, the never-checked answer. Node's daily check stays Node's |
| 4 | setup | GET /api/engines/check, /api/capabilities | ported, parity-tested; can switch on now (they read files and run `<engine> --help`). Bob has no GET /api/setup routes |
| 4 | ctx | GET /api/brain-ctx | ported, parity on 3 place homes; can switch on now (reads the brain files' headers, the engine's --help, Ollama and the `Machine`) |
| 4 | place | GET /api/brain-place, /api/guppi-cal | ported, parity on 3 place homes; cut-over: job, busy and run are Node's Lab job in memory (Rust gives nothing running) |
| 4 | speed | GET /api/speed-test, /api/pc-check | ported, parity on 3 place homes, Check this PC's Windows facts unit-tested; cut-over: running is Node's brain.speedTesting, and Check this PC leaves Node's own engine and painter (by process id) out of the other apps on the card |
| 4 | speed-log | GET /api/speed-log | ported, parity on 3 place homes; can switch on now (reads speed-log.json) |
| 4 | releases | GET /api/engines/latest | ported; parity on the answers made before GitHub is asked (no such engine, no build for this computer), the GitHub part unit-tested with a fake; can switch on now |
| 4 | voice | GET /api/talk, /api/voice/samples (voice.rs) | ported, parity on 2 voice homes (Kokoro, Piper and Chatterbox set up, samples saved and shipped, xAI picked with a key; nothing set up) and 5 older homes; can switch on now (Node reads settings, keys.json and the voice files on each call) |
| 4 | voice-run | POST /api/transcribe, /api/talk/hear, /api/speak, /api/talk/say, /api/voice/sample (voice_run.rs, runner.rs) | ported, cut-over (the Kokoro or Chatterbox worker is kept in memory by whichever side starts it): whisper-cli, Piper and the worker run through `Outside` with fakes in unit tests (heard, read aloud, kept between sayings and stopped after ten quiet minutes, failing in each of Node's ways); parity on 2 voice homes and a voice-run home (no ears, whisper-cli missing, no voice set up, samples saved, shipped and unknown). Answers 501 for Bob's own ears (his engine hearing, the default on a Mac), Ollama's hearing, an address in config.json and Talk with Bob through xAI (web calls with a body) |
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
| 4 | forge | GET /api/lab/forge, POST /api/lab/forge/card (forge.rs, lab_library.rs) | ported, parity on 3 forge-tab homes (the Forge with plans of every shape, logs with keys in them, made Bobs, keep files, mixed and plain lesson sets, a run on record that stopped; the Forge named but missing with a lesson set holding a null lesson; the Forge with its import and senses scripts and nothing made yet); can switch on now: Node reads these files on each call, asks the computer whether a run's process still runs, and closes an ended run's record, as Rust now does (forge_run.rs forge_live). The rental key is looked up as rent does (rooms::rent_key) |
| 4 | forge-writes | POST /api/lab/forge/{plan,save,allow} (forge.rs) | ported, parity on the same homes (every brain source, lesson sets with parts ticked off, ways of teaching, targets, surgery edits, caps, saved and refused plans, the start switch); off by default (cut-over group) |
| 4 | forge-run | POST /api/lab/forge/{start,stop,hf} (forge_run.rs, procs.rs) | ported, parity on the 3 forge-tab homes (each refusal on the purchase card's checks, Stop on a halted run, on a failed one and with nothing started, Hugging Face names and links that don't read and a malformed escape); off by default (cut-over group). Starting, stopping and the importer against a fake computer and Hugging Face against a fake server on 127.0.0.1 (tests/forge_run.rs); the real process calls against Lightsmith's stand-in program |
| 4 | forge-console | GET /api/lab/console{,/choices}, POST /api/lab/console/* (lab_console.rs) | ported, parity on the 3 forge-tab homes (the record and its view, help, status, watch, load's lookups, every command refused, Set up, buttons, Use Bob's brain, Open rental's plans, rentals without a key, STOP); off by default (cut-over group). The relay and the Chat against a fake brain on 127.0.0.1, commands and rentals against a fake computer (tests/lab_console.rs) |
| 4 | lab-writes | POST /api/lab/mode, /api/lab/recheck, /api/lab/pipeline/save, /api/lab/pipeline/skip (lab_writes.rs) | ported, parity on the forge home (Pro and Simple, the recheck switch with a value that is not true, pipelines with no name, no steps, unknown steps, a first step taking from the one before, key-named fields and key-shaped words left out, saved again keeping when it was made; skipping and unskipping steps, a step by its digits, steps past the end, no step, no pipeline, and a pipeline whose steps are text); off by default (group "lab-writes"). Node behaviour kept: the skip answer lists the skipped steps in the order they were added while the file keeps them sorted; the skip file is spaced by one and the save by two; a pipeline file with no slug is written again as pipelines/undefined.json; a pipeline whose steps are text counts each letter as a step |
| 4 | lab: jobs | POST /api/lab/* (about 66 left: plan, start, stop, use, compare, write, build, set, challenge, ladder, forge, home, refusals, peek, step, pipeline/go, protocol, queue, mistakes, mypack, library, guard, learn, senses, full, diffusion, lessons, usage, estimate, recipes/apply, engine, save, recipe) | not started (cut-over: one Lab job at a time, trial engines, llama-imatrix, llama-quantize, Bob's own cutter) |
| 4 | lab: Forge console | GET /api/lab/console, /api/lab/console/choices; POST /api/lab/console/{send,stop,clear,newchat,load,setup,decide,answer,button,allow,hold,tojob,usebob,rentals,rental/plan,rental/end,rental/endpod,rental/takeover} | not started (rented machines: never contacted in tests) |
| 4 | rent | GET /api/rent (rent.rs) | ported, parity on 6 rent homes (rentals of every service and card, a card named after an object's own names, repeated and broken rentals, limits as text, a ledger with rows this month and before, times and dollars as text, rows that aren't rows; switches, limits and lists of the wrong shapes; a null rental, null limits and a null ledger row; a locked-box home whose key a rental names); cut-over: the machines running, the leftovers found at start, the Hire it approval and the ledger are Node's memory (Rust gives a Node that has hired nothing since it started). A saved rental without a good id answers 501 (Node gives it a new random id on every read) |
| 4 | rent-writes | POST /api/rent/{settings,add,find,price,edit,remove,stop,stop-leftover,check,answer,forget} (rent.rs) | ported, parity on the same homes (each privacy card before a service goes on, adds refused and made with and without the slot, Find it and Check the price without a key or at a plain address, edits refused and made, removing the slotted rental); off by default (cut-over group). Find it and Check the price ask the service's model list through `Outside` only with that service's key (unit-tested with a fake; tests never reach a service). Rust starts and stops no machine: Stop answers with nothing stopped, Stop on a leftover answers 404, Look again answers 501 when a machine service is on with its key (Node asks the service), and the Hire it card is always too old (the cards are made in an agent turn on Node) |
| 4 | pictures | the picture engine behind the agent's picture tools (painter.rs, painter_run.rs: sd-server or sd-cli) | cut-over, not wired: sd-cli's and sd-server's command lines, the sd-server request body, the memory-saving flags for each card size (paintFlags), the output name and the made-file check are byte-identical to Node's in 39 cases (tests/painter_args.rs); sd-cli run once and sd-server started and waited for until its model is ready (painter_run.rs, fakes in unit tests); left: the routes that use them, sd-server's idle unload, graphics-card headroom, restarts, a leftover sd-server after a crash, the img_gen and vid_gen calls and their progress, ComfyUI, Now running's picture line |
| 4 | pictures: writes | POST /api/more-pictures | not started (settings write and a download) |
| 4 | bob-net | GET /api/share-brains/link-log, /api/bob-net/carry-out (bob_net.rs, bob_net_reads.rs) | ported, parity on 3 Bob-Net homes (the link log and its older part with a byte-order mark, CRLF and blank lines, every kind of line count; Bobs at Tailscale addresses and names, a bad port, outside and home addresses with Home network access switched off, no address, a number, an entry that isn't a Bob) and the fresh home; can switch on now (files only). A home address while Home network access is on is checked against this computer's own networks (Machine.nics, as os.networkInterfaces; bob_net_reads.rs) |
| 4 | bob-net-live | GET /api/lend/powers, /api/bob-net/glance (bob_net.rs) | ported, parity on the same homes; cut-over: a lent card and the phone's glance are Node's memory; 501 for the lent card's powers while Lend my GPU is on, and the glance while Share status with my phone is on |
| 4 | bob-net-writes | POST /api/share-brains/wifi, /api/net-chat/answer (bob_net_writes.rs) | Node's refusals and net-chat/answer, parity on the Bob-Net homes and the fresh home; 501 for calibrating the Wi-Fi; off by default (cut-over group) |
| 4 | bob-net-talk | GET/POST /api/share-brains, GET/POST /api/bob-net/pair, POST /api/bob-net/{answer,carry-out}; from another Bob through the door: POST /api/bob-net/{carry,introduce}, GET/POST /api/bob-net/cards (bob_net_talk.rs, lenders.rs, pairing.rs) | ported; tested against second and third Rust Bobs behind fake doors on 127.0.0.1 (tests/bob_net_talk.rs): a hello signing in through the passcode form, a chat carried over, a card shown and taken down, a sealed pairing both ways; saving writes config.json with its secrets locked. Cut-over (the hellos, cookies, pairings, introductions and cards shown are held by whichever side answers); parity against Node unproven in our lab, as we have yet to test it (Node would listen on this computer's networks) |
| 4 | bob-net-door | /api/pair/* (through the door, before signing in), POST /api/lend/card, /api/lend/chat, /api/guest/jobs*, /api/bob-net/files/*, /api/net-files* (pairing.rs, bob_net_talk.rs) | the pairing door ported (tested end to end); the rest gives Node's refusals and answers 501 by name where the engine, the card server, the chat desk or a copy is needed; cut-over |
| 4 | bob-net-net | GET /api/share-brains/{links,wifi}, /api/bob-net/{find,tailnet,cube,party}, /api/net-overlay, /api/lend/hello (bob_net_reads.rs) | links, wifi, find, tailnet and lend/hello (with lending, jobs and checks off) ported, this computer's networks read through Machine and Outside; cube, party and net-overlay answer 501 (the engine's state, Node's coding agents and rooms); cut-over |
| 4 | games | GET /api/games, /api/adventure, /api/adventure/players (games.rs) | ported, parity on 7 games homes (a kept game of each of hangman, Hidden fleet, Trivia night with two players, Mini crossword, Code breaker, Riddles picked up again; scores, Bob's new words of every shape, daily streaks, kept stories; saved campaigns, characters, beasts met, the clan roll; Gaming on, nothing equipped, keeping off) and the fresh home; cut-over: the game being played, Adventure's live game and the Bobs on Bob-Net are Node's memory (Rust gives the game kept on file or none, and no game at the table) |
| 4 | games: files | GET /api/adventure/storybook/<id>, .../<id>/save, /api/adventure/export/<id> (storybook.rs) | ported, parity on 2 raw homes (a campaign with scenes before, between and after the log, pictures from the painter put inside, a missing one, every kind of log line, the party from you, a friend and Bob-Net, quests done and not; one with nothing; a file with a byte-order mark; ids missing and malformed; scenes saved as an object, 409 as in Node); cut-over: Node shows the game at the table from its memory, Rust the saved one |
| 4 | games: more | GET /api/adventure/journey, /api/games/story; POST /api/games/*, /api/adventure/* | not started: the journey is checked against its land, made by journey-world.js (not ported); the story is a page of its own; the POSTs play the games with a brain |
| 4 | rooms-live | GET /api/telegram, /api/coding-agents (rooms.rs) | ported, parity on 4 rooms homes (Bob on Telegram off, on and paired with no token, settings of the wrong shapes; coding agents of every kind and state with repeated names, more than twelve, kinds Node takes from Object's own names, ids as numbers, a custom program; Claude Code's hooks in every event, in three, and in shapes that make Node's check throw; files missing, null, not JSON or with a byte-order mark) and the fresh home; cut-over: Node's Telegram bridge (its poll loop, bot name and pairing code) and its coding agents (their runs, the Claude Code sessions outside Bob) are memory made at start, so Rust answers as Node does right after start with nothing running, and answers 501 while Bob on Telegram is on and waiting to be paired (Node's random code) and while it is on with a token (talking to Telegram). A token sealed in the locked box is opened with it (parity on 3 locked-box homes) |
| 4 | rooms | GET /api/email-account (rooms.rs) | ported, parity on 3 locked-box homes (a saved app password that opens and one that doesn't, known and unknown mail servers, a sending server of its own, odd ports and folder names), the fresh home and a rooms home; can switch on now (Node reads settings and the locked store on each call) |
| 4 | rooms: more | GET /api/discord, /api/rooms/discord, /api/claude-door; the POSTs of all six and of /api/email-account | not started: Discord's page is its bridge in memory (the gateway connection, channel names heard, the Keep order queue, the group chat); Hands for Claude counts the tools Bob offers, from Node's tool table made at start (as for routines), and reads the Claude apps' own settings; the POSTs write config.json, the locked box and Claude Code's settings |
| 4 | refs | GET /api/refs (refs.rs) | ported, parity on 3 homes (PNG, JPEG upright, on its side and upside down with the EXIF note little- and big-endian, WebP of all three kinds, words, a cut-off file, a missing file, sizes kept in refs.json, a name with a leading slash, an empty name; a null entry and a name that isn't text, both 500 as in Node); can switch on now (Node reads the shelf on each call) |
| 4 | memory | GET /api/memory/text (memory.rs) | ported, parity on 2 memory homes (a file with a byte-order mark, Windows line ends, a byte that isn't UTF-8 and a zero byte; a scrambled file, 401 as Node answers while locked) and the fresh home (no file); cut-over: Node opens a scrambled file once the passcode was typed (the key is its memory), Rust never does |
| 4 | memory: more | /memory/sources, /memory/forget, /memory/recall, /api/fade, /api/amnesia, POST /api/memory/text, POST /api/refs* | not started (GET /api/memory/sources needs the housekeeper's chat summaries Node holds and the day in the computer's own time zone; GET /api/fade needs the chat history Node holds and the clock; GET /api/amnesia counts what Bob made, Node's made list) |
| 4 | safety | GET /api/lock/state, /api/lock, /api/quarantine, /api/no-internet (safety.rs) | ported, parity on 2 safety homes (a lock switched off with a passcode, the idle time past a day and encryption ticked; quarantine on with someone in it and more history than shown, a retired reviewer name on the clan roll; allowed sites of every shape; nothing set, a quarantine file of the wrong shapes and a reviewer with no name) and the fresh home; can switch on now (Node reads these files and settings on each call) |
| 4 | safety-live | GET /api/private-web, /api/trace-log (safety.rs) | ported, parity on the same 3 homes (log files rolled, live, kept and others beside them); cut-over: Private web's desktop and browser are the desktop window's (Electron), the monitoring log's recent turns are Node's memory (Rust gives what Node gives with no window and nothing logged yet) |
| 4 | safety: more | POST /api/lock, /lock/now, /lock/reset, /lock/spare/*, /api/spares, /api/secrets, /api/phone-access, /phone-access/firewall, /api/apps-door, /api/quarantine/*, POST /api/private-web, /api/no-internet, /api/trace-log, GET /api/trace-log/text, /api/net-log | not started: the writes; GET /api/lock/reset and /api/spares are Node's spare keys and other Bobs in memory, /api/secrets is the locked box (the system's key keeper), /api/phone-access asks the network and the firewall, /api/apps-door needs the door's key from config.json (a secret Rust leaves out of cfg) and the Tailscale addresses, /api/net-log is Node's memory. GET /api/trace-log/text is ported (group safety, parity on 2 raw homes) |
| 4 | helpers | GET /api/howtos, /api/own-kit, /api/adventure/journey/trophies (helpers.rs) | ported, parity on 2 kit homes (how-tos live, on the shelf and past their 30 days, made tools live and shelved, trophies cleaned and kept; a null how-to and a trophies file that isn't a list); can switch on now (Node reads these files on each call) |
| 4 | prompts | GET /api/prompts, /api/honesty (helpers.rs) | ported, parity on 2 homes (saved prompts cleaned, named from their words, ids kept, repeated or made; honesty scores before and after ten answers, corrections over the answers, kinds of every shape; nothing saved); cut-over: canPick is whether Bob's own window has the file picker (Electron, Node's memory), and Node reads honesty.json once and keeps it in memory |
| 4 | helpers: more | POST /api/howtos, /api/own-kit, /api/prompts; /api/more-tools, /api/search-backup, /api/harness*, /api/crash*, /api/health, /api/quiet, /api/settings-undo, /api/chat/try, /api/guest, /api/gpu, /api/downloads | not started (GET /api/more-tools needs the locked store; /api/quiet and /api/harness need the computer's own time zone) |
| 4 | files | POST /api/file/info, GET /api/file/peek, /api/made, /api/home (files.rs) | ported, parity on 2 files homes (mentions of every shape: inside the inn, a painter picture by its /images/ link, a secret, the settings file, a folder, a missing file, quoted, outside every allowed folder, a number; the start of text files of every length and a binary one; Made by Bob with repeats, a missing file, a file outside, a folder, a date that is text, no date, its kind, words and limit filters, and a painter picture not on the list; the home's sizes; a list entry with no path, 500 as in Node) and the fresh home; can switch on now (Node reads these files on each call) |
| 4 | files: raw | GET /api/file, /images/*, /api/thumb, /api/song (files.rs, wave.rs) | ported, parity on 2 raw homes (pages, text, plain bytes, models and unknown kinds with their types and the sandbox header; folders, missing files, secrets and the settings file refused; pictures by name, with a space, a bad escape, a name with a path; songs in 16-, 24-, 8- and float WAV, extensible, streamed, silent, short, broken, an MP3, bars asked as 4, 500, text and 33.5, a song's details of every shape, a Made list Node can't read; thumbnails for a picture, a clip with no FFmpeg, a file that has none); can switch on now (Node reads the files on each call; the thumbnail cache is written as Node writes it) |
| 4 | chats: save | GET /api/chats/save (chat_export.rs) | ported, parity on the same 2 homes (Markdown, JSON and PDF; a chat with older messages, pictures, tool steps, forgotten and kept words; a title with letters NFKD turns into others; an empty chat; a bad id, none, the switch off); can switch on now |
| 4 | files: more | GET /api/file/doc, /api/file/pdf; POST /api/open, /api/clipboard, /api/save-as, /api/diagram/save, /api/help-bundle, /api/chats/share, /chats/look, /chats/bring-in, /api/open-at, /api/jobs/undo, /api/home (move) | not started: opening, the clipboard and moving the home are Bob's own window (Electron); the rest write |
| 4 | app | GET /api/update/status (app.rs) | ported, parity on 2 files homes (an update stuck starting with the launch log's last line; one with no start time and an error already written) and the fresh home (none); can switch on now (Node reads update-status.json on each call) |
| 4 | app-live | POST /api/activity (app.rs) | ported, parity on the same 3 homes; cut-over: the time of the last activity is Node's memory (brain.lastActivity); Rust answers as Node does; bob-core's `Brain::activity` touches the chat desk's idle clock for it, as for any POST |
| 4 | app: backup | GET /api/backup (app.rs) | ported, parity on 3 locked-box homes (keys by every kind of name, opened, unopenable, plain, with a line break, empty; the phone passcode sealed and too short; apps' environments as objects and lists, with ids that aren't text; backup settings and state of odd shapes), the fresh home and a rooms home; in the app group. Inside Bob's own window (BOB_APP_DIR set) it answers 501: Node can then start Bob again for a restore (canRestart), which Rust can't tell |
| 4 | app: more | POST /api/backup*, /api/update/check, /api/update/{start,cancel,...}, /api/quit, /api/uninstall, /api/watchdog/restart, /api/window-front, /api/window-bar, /api/wake, /api/stop-after, /api/gaming-lock, /api/pick-folder, /api/self-work/copy | not started: the backup POSTs write zips and restores; /api/update/check asks GitHub and compares with Bob's own version; /api/uninstall, the window routes and the folder picker are Bob's own window (Electron); the rest write or stop Bob |
| 5 | chat-writes | POST /api/chat/msg-edit, /api/chat/msg-delete, /api/chat/redo, /api/chat/clear, /api/pins, /api/pin, /api/topics/{rename,edit,pin,fade,merge,move,accept}; fading in delete mode (the desk's minute timer) | cut-over: 47 calls on the chat-writes home, each write compared with Node by its answer and the files it changed (tests/parity.rs); the sweep unit-tested |
| 5 | settings-writes | POST /api/settings, /api/settings-undo | cut-over: 109 calls on the settings-writes home and 10 on settings-undo, each answer and the files it changed compared with Node (below) |
| 5 | model-writes | POST /api/models/{role,use,cancel,pause,resume,move,remove,clear,download,scan}, /api/catalog/latest, /api/presets, /api/presets/pick | cut-over: 53 calls on the model-writes home, each answer and the files it changed compared with Node; real downloads in tests/downloads.rs against a fake server on this computer |
| 5 | tidy | POST /api/topics/forget (chat-writes) and GET /api/topics/forget-preview (chats); GET /api/hk, POST /api/hk/scan, /api/hk/tidy, /api/hk/run; POST /api/chat/compact (agent) | cut-over: 23 calls on the forget and tidy homes compared with Node by answer and files, the logbook's lines included (tests/parity.rs); "Tidy up now" and "Sum up and carry on" replayed against Node's recordings with the fake model server (tests/live.rs: requests, queue and housekeeping events, the files they leave); recycle.rs, the logbook and Tasks tidies, the rounds in Tasks and the idle round every five minutes unit-tested |
| 6 | write inventory | every other POST outside Lab, hands, voice, pictures and Bob-Net (listed by area under "Write routes still Node's") | not started |

## Writes (cut-over groups)

A write is ported with parity on its answer and on the files it leaves: tests/parity.rs takes every file of the home
copy before and after each call that isn't a GET, on Node's copy and on Rust's, and compares what was made, changed or
deleted (`files` in the recordings). The temp folder reads <HOME>; a time the call stamped (milliseconds, an ISO time
or a saved chat's "2026-11-11 09:30" or a logbook line's "2026-11-11, 09:30", within a day of the call) reads <NOW>, in
answers too; a new message id (eight random hex digits not in the home already) reads <NEWID>. `ignoreFiles` in
cases.json lists the files left out, each with its reason (a pattern may hold one *, for the part that changes, such as a
day in a file name). The logbook (inn/logbook.md) is compared by
the lines each call added, not its whole text: Node writes lines of its own as it starts (its one-time fixes, "Bob
started on port N"), which the Rust copy never gets; its "start" line and its engine's "model" lines (waking a brain
after a session change, which Lightsmith's engine does at the next job) are left out. Node's start-up walk of the model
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
- The equip plan (1.5.91, `equip: { modelId: [slot ids] }`): planEquip keeps it in equip-plan.json (two spaces;
  slots Bob doesn't have and models not in the catalogue left out; deleted once empty), even when the download is
  then refused (409). applyEquip runs when a download ends, before "done" goes out, and when the shop starts (the
  first call that needs it; Node at start): each planned model that is here has its slots filled as server.js
  equipHook does (a session brain merged into sessionBrains, the topic matcher into housekeeping, the rest through
  setRole with its logbook line "<slot> -> <value> (put in its slot when its download finished)"), the "equipped"
  event goes out, and the model leaves the plan. A slot that won't take it stays as it was.
- thenJob (1.5.38): the chat job waits in Tasks for the first download (brain-queue.js waitForDownload: `after`
  { id, ids, name } on the job in queue.json, the carry-on note "the <names> the user downloaded for this are on the
  PC now", a logbook line). Every change to the download list tells the desk (downloadsChanged); the pump skips the
  job until every download is done (downloadReady), and one that failed, was cancelled or left the list sends it to
  Tasks as interrupted with Node's reason. A job still running when told to wait goes back in line at its end,
  keeping its doneAt and steps, as in Node. The desk asks the shop through `agent::live::Downloads`, outside its own
  lock.
- Through Ollama (Ollama as the engine in config.json, a brain with an Ollama name): pullOllama, POST
  <ollamaUrl>/api/pull streamed (chunked JSON lines), each layer's bytes added up, "verifying" as the checking
  phase, Ollama's error line as "Ollama: <words>", ten quiet minutes as the stop. Ollama not answering: Bob's own
  files when the brain has them, else Node's plain reason. The answer to Download says "starting" (Node asks Ollama
  for its list before its first wait). Tested against a fake Ollama on this computer (tests/downloads.rs).
- Not ported, answered 501 before anything is added (and before an equip plan is kept): an engine (engines.js
  installEngine: GitHub's release archives, unpacking, stopping the engine), a brain that needs a Hugging Face account
  (its key is in the locked secrets), ACE-Step's checkpoints, and a brain that comes only through Ollama while Ollama
  isn't the engine (Node puts it on the list and it fails there). Resume answers 501 for one of these. One already
  queued when the shop starts stays queued.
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

**tidy** (recycle.rs, housekeeping.rs, hk_brain.rs; group "tidy", with /api/topics/forget in chat-writes and
/api/chat/compact in agent). Forgetting a topic, the housekeeping scan and tidy, "Tidy up now" and "Sum up and carry
on". Everything thrown away goes through recycle.rs: Bob's own trash (inn/bob/trash/<UTC day>/) off Windows, the
Recycle Bin through PowerShell on Windows, the desktop Trash only when recycleBin is set; chosen from the `Machine`'s
platform, and under a test (BOB_TEST in the `Machine`'s environment, which `Machine::test` sets) always the own trash,
so no test reaches a real Recycle Bin. A copy of a chat before forgetting, or of the memory file before a tidy, goes
to tidy-backups/"<name> (<why> YYYY-MM-DD-HH-MM)<ext>" and is thrown away at once (backupToBin). The parity homes
"forget" and "tidy" set old file times from mtimes.json; trash folders and copies are compared with their dates as
<DATE>. Node behaviour kept:

- Forgetting swaps each of the topic's exchanges for "[forgotten: <name>]" and "(Forgotten, as you asked.)" in the
  recent and the older part of every chat it came from. The recent part is saved stamped and not trimmed, the older
  part unstamped (deleted when empty), and the summary starts again (summary "", upto 0). topics.json is saved once
  per chat the topic came from, then once more for the topic. Mode "all" also takes the memory lines tagged with the
  topic out (backup, then a memory-changes.jsonl line by "housekeeping") and removes the topic; mode "note" keeps it
  with its note, marked forgotten.
- The scan's items are held between calls (Node's memory); POST /api/hk/tidy scans first when none are held.
- "keep" records the kept time but leaves the item in the held list until the next scan (Node's `continue` skips
  taking it out).
- Every tidy drops kept answers older than a year, so a chat kept that long ago comes back at the next scan.
- Pinning a picture name takes only picture items out of the held list, while the next scan skips a sound file of
  that name too.
- An empty chat's summary is titled with its id; a file under 512 bytes is "(0 KB)".
- On a Mac with recycleBin set, Node writes a freedesktop.org Trash (Trash/files and Trash/info), not ~/.Trash.
  Lightsmith's default off Windows is its own trash folder: Node's desktop-Trash default depends on Electron's shell,
  which Lightsmith doesn't run.
- The housekeeping brain is never loaded for a question: with no brain running it fails ("fetch failed"), so "Sum up
  and carry on" then moves the older part and answers summed: false. A question gets the engine's reply limit (the
  chat memory it holds that brain with), the answer is the text from its first "{" to its last "}" read as JSON.
- "Tidy up now" answers { started: true } at once, then sums up and sorts every chat, scans, does the automatic
  tidies, sends "tidy" when something waits for an answer and "tidy-done" with what it did. A chat whose question
  fails leaves its error on the round and the round goes on. Each round that asks a brain is a row in Tasks
  (housekeeping-runs.json); Stop on it stops the question being asked, and since a round started by hand goes on,
  the next chat's question starts a new row.
- A new chat message stops any housekeeping question at once (enqueue's housekeeper.pause()).
- Topics' new ids are random (8 hex), as Node's; refreshTopics moves its cursor even when the brain's answer had no
  topics, and counts that chat as sorted.

Deliberate difference: the housekeeping brain's questions go with thinking off (`enable_thinking: false` and the
sampling that goes with it), as the owner's rule allows thinking on plan and review steps only; Node leaves thinking
to the brain. tests/live.rs takes such a request as Node's when it differs only there (as for Max on one brain).

Not ported (501 by name, before anything changes): "Tidy up now" with Lock my chats and memory, Expiring memories,
the weekly digest, Relevant memories only, Memory sources or the document index on, or with an embedding model on
this computer (Node then files topics by meaning and keeps their vectors; without one it matches names, as here);
"Sum up and carry on" in a guest chat or with the lock on.

The idle round (housekeeping.js tick on its five-minute timer, hk_brain.rs `tick`): started with the desk (the agent
group), it does nothing unless housekeeping is on and Bob is idle: no job running or waiting and ten quiet minutes
since the last activity (the desk's `touch`: a chat message, a turn's end, a session switch, and any POST but
/api/quit, which bob-core passes on through `Brain::activity`, as server.js sets brain.lastActivity). It asks the
housekeeping brain only while that brain is the one loaded (or Wake the brain for it is on), stops at the next chat
once the user is back (the round in Tasks says so), scans at most every six hours (SCAN_EVERY), does the automatic
tidies ("tidied by itself: ..."), says what waits ("tidy") at most once a day (ASK_EVERY) and notes lastRun. With
any of the parts above switched on, or a person's profile in use (profileNow), the timer's round waits rather than
do half of Node's. Unit-tested with the desk's clock (the_idle_round_waits_for_quiet); GET /api/idle still counts
from its first call.

**The logbook** (logbook.rs, brain.js log): one line per thing Bob did, "- <en-CA short date and time in Bob's time
zone> | kind | words", squashed to one line and cut at 200 characters, " | turn <tag>" inside a chat turn, the header
first when the file is missing; writing it never fails a route. The time zone is read from the system's zone files
(zone.rs: TZif and its closing POSIX rule) only by the app; tests and Windows use UTC for any other zone (masked to
<NOW> in parity either way; unproven in our lab, as we have yet to test other zones on Windows). Written as Node writes
them by every ported write: Settings ("changed: <keys>", the engine named, "saving what Bob makes in", "Qwen word
settings", "session | now <id>"), Put it back, the presets and a chat's preset, Bob's models and roles, editing,
deleting, Try again and clearing chats, merging topics, forgetting a topic, tidying (each item, or why it couldn't),
the housekeeping brain's summaries and filing, the Set it up cards, a job waiting for a download. Node's guest-word
filter has nothing to do here (Lightsmith runs no guest chats).

The agent turn writes its own lines too (flow.rs through the Driver's `log`, live.rs, tool_errors.rs): "chat" (the
message's size in UTF-16 units, never its words, or "carried on with the same ask"), "turn" (steps, retries, fixes,
seconds and why it stopped, turn-log.js whyLine), "error" with its cause, and the effort, loop, honesty, toolbox,
facts, rent, warn, moot, tool, approval, handoff, queue, jobs and setup lines of brain-run-on.js, brain-turns.js,
run-tools.js and the approval cards. tests/live.rs compares every line the 78 recordings add to inn/logbook.md with
Node's (1077 lines; record.mjs captures them), turn tags numbered and the seconds in the turn line masked, as Node's
recorder times turns with the wall clock. Node's quirks kept: retries count a checkTurn nudge twice (ledger plus
nudged); asks count every brain request, reviewers included; the record's context is the first run's; "carrying on"
reads "Infinity left" when the job has no step limit; loopUsed rides on the job's extra field, so it lands in
queue.json as in Node. Max on one brain answers without thinking by the owner's rule (above), so its steps differ from
Node's, but it writes no "tool steps: no thinking" line, as Node writes none there. Deliberate differences: the times
come from the desk's clock (setup.now), never the real one; the tool error tally (tool-errors.json, "has failed N times today" once a day at 3 or more and three times its usual day) is
written at each change where Node waits 5 s; a job resumed while nothing runs reads "working" in its jobs line, as
Node's synchronous pump has already started it. Not compared: the engine and model lines (llama-server's own words).

Not ported, so not in ROUTES (Node keeps answering them while it runs): /api/chat/try, /api/chat/save-test,
/api/chats/share, look and bring-in, and the `redo` field of POST /api/chat that follows Try again (the agent still
refuses it by name).

**setup answer** (POST /api/setup/answer, group "agent", live.rs post_setup_answer). The desk keeps every Set it up
card it shows by id, with its switch or the model shop's plan and its job, a day (SetupOffers). Node behaviour kept:

- Not now answers { ok: true, done: "none" }; a card answered before, or unknown, "That card is too old now. Ask me
  again." Either way the card is gone.
- Switch it on saves the setting (webSearch, workshop.enabled, or a Hand through the Hands settings with the "hands"
  event, as saveHands does), sends settings-changed, and the job carries on with "[Bob note, not from the user: the
  user switched on <name> for this. Do what they asked.]" (carryOnNow: back in line at the end, its steps cleared; a
  job still answering takes the note when its reply ends). A switch that is on already (or Hands held) answers "That
  setting couldn't be switched on from here. It's in Settings."
- Web search shows its privacy card first (428) until the press comes again with x-bob-privacy-ok: web-search; the
  card stays until then.

Tested in tests/live.rs on two recordings (setup-answer, setup-answer-web): the answers, settings.json, the events,
and the job that carries on (the Rust agent then refuses Hands by name, as it does any turn with Hands on, so that
job's requests are not compared). The model shop's cards (answerSetup's plan): a model already here goes into its
slot (planEquip, applyEquip; "put <id> in its slot (your click)"; the job carries on with "<name> is in its slot
now"); Download it checks the disk has the downloads' size and 2 GB more ("Not enough free disk: free up N GB, then
ask me again."), plans the slots, puts the downloads on the list and the job waits for all of them (waitForDownload),
answering { ok, done: "download", names, size }; a download the shop refuses answers ok: false with its reason, as
Node's catch does. "Not now" and "switched on <key> (your click)" go in the logbook. Tested in tests/downloads.rs
(a card added to the desk, downloads from the fake Hugging Face) and live.rs's unit tests (the job waiting, then
interrupted). Not ported (501 by name, before the card is taken): a card whose download includes an engine. The
folder card (offerFolder) is never shown by the Rust agent.

### Write routes still Node's (inventory)

Every POST, PUT and DELETE route in server.js and the route modules it loads (Bob 4ac3ae6), found by searching them
for a write method beside a path, less what the cut-over groups above answer. Lab, hands, voice, pictures and Bob-Net
are left to their own port (/api/lab/*, /api/hands/*, /api/speak, /api/talk*, /api/transcribe, /api/voice/*,
/api/more-pictures, /api/bob-net/*, /api/net-chat/answer, /api/lend/*, /api/net-files*, /api/share-brains*,
/api/guest/jobs: the bob-net groups above answer or name each one). A route here that also answers GET keeps its GET where a read group has it.

| Area | Routes | What it would take |
|---|---|---|
| Chats | /api/chat/try, /api/chat/save-test, /api/chats/share, /api/chats/look, /api/chats/bring-in, /api/fade, /api/amnesia | share links, importing other apps' chats, the fade switch's sweep settings |
| Jobs and the agent | /api/stop-after, /api/jobs/undo, /api/wake, /api/open-at, /api/coding-agents, /api/coding-agents/ask, /api/coding-agents/hook, /api/prompts, /api/checkins | the desk's Stop after, undoing a finished job's files, waking the brain, coding agents outside Bob, the / menu's saved prompts, check-ins |
| Memory and documents | /api/memory/forget, /api/memory/recall, /api/memory/text, /api/digest/now, /api/howtos/answer, /api/howtos/edit, /api/howtos/delete, /api/own-kit/delete, /api/own-kit/restore, /api/own-kit/purge, /api/refs, /api/refs/update, /api/refs/delete, /api/refs/upright, /api/save-as, /api/diagram/save | memory files and their vectors, the weekly digest, how-tos and Bob's own kit (with their shelf), attached files, Save as through FFmpeg |
| Harness switches | /api/harness, /api/harness/clear, /api/harness/show, /api/quiet, /api/weekly, /api/guest, /api/crash/report | harness.js records, clearing Settings undo's list, quiet hours, the weekly report, guest chats, crash reports |
| Settings and this computer | /api/everyday/spending, /api/everyday/seen, /api/everyday/focus, /api/everyday/profiles, /api/users/switch, /api/lock, /api/lock/now, /api/lock/reset, /api/spares, /api/secrets, /api/backup, /api/backup/save, /api/backup/now, /api/backup/restore, /api/backup/pick, /api/backup/browse, /api/backup/restart, /api/self-work/copy, /api/more-tools, /api/search-backup, /api/private-web, /api/trace-log, /api/quarantine/release, /api/quarantine/settings, /api/email-account, /api/telegram, /api/discord, /api/gaming-lock, /api/pick-folder, /api/clipboard, /api/open, /api/home, /api/phone-access, /api/phone-access/firewall, /api/apps-door, /api/pair/*, /login, /unlock | the passcode lock and the vault key, people's profiles, the locked secrets store, backups (zip, restore, restart), git for repositories, the privacy cards for outside services, Telegram and Discord, folder and file pickers and the system's open, the firewall rule for phones, pairing |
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
  secret, botToken or doorKey (secret-box.js SECRET_FIELDS), in config.json and settings.json alike. Settings reads
  keys.json only for whether a key is there (`config::key_saved`: HF_TOKEN, XAI_API_KEY), and a locked one counts as
  there; the routes that need a key's value open it with the locked box (secret_box.rs).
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
| POST /api/models/download of an engine or a brain behind a Hugging Face account | engines.js installEngine (GitHub's release archives, unpacking, stopping llama-server) and reading HF_TOKEN from the locked secrets (signedFetch). Model downloads, Ollama pulls, the equip plan and thenJob are ported (shop.rs, live.rs) |
| POST /api/setup/answer with an engine to download | installEngine, as above (the rest of the card is ported in group "agent") |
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
- The runners (voice_run.rs, runner.rs): whisper-cli and Piper run to their end with Node's 60-second limits (they
  are programs, not brain calls); the Kokoro or Chatterbox worker is one Python process per engine and program, kept
  and stopped after ten quiet minutes (looked at every half minute), each job given Node's 15 minutes. A program gets
  Bob's environment (the `Machine`'s) with the keys Bob adds on top. Error words are Node's: "spawn <file> ENOENT"
  (EACCES, else UNKNOWN), "Command failed: <program and arguments>" with whisper-cli's error output, Piper's code
  ("null" when stopped) and last words, the worker's ERR line or "stopped (code N)" with its last two error lines.
- Rust runs one job at a time per worker (Node writes several job lines without waiting; the worker answers them in
  turn either way), and two clicks on the same voice sample at once make it twice where Node waits for the first.
  The temporary files' random names are Rust's own.
- When Bob's own ears are ported: Node gives them 90 seconds in all for one hearing (a brain call); Lightsmith's
  rule is a connect timeout only, with /health asked before the ears are called lost.
- Node behaviour kept: with xAI picked and a key saved, Talk with Bob asks xAI on the internet first, so the parity
  homes never send a talk recording to a home with an xAI key.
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

## The Forge tab (forge.rs, lab_library.rs)

- The fixed lists (the ways to make a brain and those left out, teaching jobs, preference kinds, ways of thinking and
  their clashes, the personality rows, the estimate's rates, the console's help and the rental cards) come from Bob's
  source through `node brain/tools/forge-tables.mjs <bob>/app` (data/forge-tables.json). Run it again when Bob changes
  them, then record again.
- lab_library.rs is lab-library.js: a lesson set's parts (categories, sources, ways of thinking) and the picked copy
  the Forge reads when parts are ticked off (picked-<hash>/lessons.jsonl beside toolsets.json, older picked copies
  removed). The hash takes the lesson file's size and time, so the parity homes fix those times in mtimes.json.
- Node behaviour kept: GET /api/lab/forge writes each lesson set's parts.json as a cache, so Rust's GET does too (a
  later write's files then match). A lesson set holding a null lesson makes the GET answer 400 ("Cannot read
  properties of null"). A Hugging Face dataset link given as the brain still sets the teacher. Target names that look
  like whole numbers come first in the plan's targets (JavaScript's object key order). A brain pick given as a list
  reads as its text ("forge:Riker") and is then sliced as a list, so it names no brain. A plan whose skills are text makes "strong" throw Node's `in` TypeError
  (400). A plan's extra lessons are made unique as a JavaScript Set (repeated text and numbers once each). Saved plans whose rungs are text answer the card
  with "(plan.rungs || []).map is not a function". The log tail hides key-shaped words with the same pattern as Node.
- A keep file's id is the sha1 of its full path, which differs between the two home copies, so the parity test leaves
  /keepFiles/N/id out of the comparison.
- Start, Stop and the Hugging Face lookup (forge_run.rs, group "forge-run", cut-over): forgeStart, forgeStop and forgeHf.
  The Forge is Bob's own Node script, so it is run with Node: BOB_NODE when set (as the Lightsmith app starts the
  brain), else node on the PATH (procs.rs node_exe; unproven in our lab beyond Linux, as we have yet to test). It is
  started detached with its output added to the run's log and "yes" typed for the owner, the input left open ten
  minutes, as launchForge does; only the rental key is added to its environment. Whether it still runs is asked of
  the computer (process.kill(pid, 0); on Windows OpenProcess and GetExitCodeProcess, unproven in our lab, as we have yet
  to test on Windows) and Stop sends SIGTERM (TerminateProcess on Windows) before forge.mjs --kill <pod> for this run's
  card only. A launched program is reaped on its own thread when it ends, so it never stays "alive" as a zombie.
  Processes go through `Outside` (launch, alive, kill, run_in), so tests use fakes. GET /api/lab/forge now answers a
  record with a process id (running is the computer's answer) and closes an ended run's record with its end and about
  what its card cost (runCost), as Node's forgeLive does while answering, where it answered 501 before.
- Hugging Face is asked through `Fetch` (curl, https only, a connect timeout and no whole-request timeout), a redirect
  refused as Node's redirect: 'error' refuses it. HF_TOKEN (the environment's, else the locked store's, as keyValue)
  goes only to huggingface.co in a header and never into an answer.
- Node behaviour kept: a plan with lessons from Hugging Face has the Forge's importer run first on a copy of the plan
  (<log>.plan.json); the record says importing before its end is seen, and an importer that fails, or leaves lessons
  behind, appends why to the log ("importer exit null" when a signal ended it) and never starts the run. An importer that
  couldn't start counts as exit -1. Stop on a record with no plan file reads the plan as {}; one whose plan file holds
  null answers Node's TypeError (400). A licence list on a card that is empty reads "undefined" (String(undefined)).
  An architectures value given as text gives its first letter. A process id written as text ("12") counts, as
  process.kill takes it.
- Answered 501 where Node would hand forge.mjs a number for a pod id (a pod record or a run record whose pod is a
  number), and for a licence tag that isn't text.
- The forge-tab-odd home's forge-live.json names a log file that is missing. A log given as a number would make Node
  read that file descriptor and hang, which no test should do.
- The console (lab_console.rs, group "forge-console", cut-over): lab-console.js with lab-forge-jobs.js forgeLook,
  forgeResume, forgeEndPod and forgeHalt, and the Lab step's and protocol step's stop (stepStop, protocolStop). It is
  memory held while the brain runs (the record, the relay, the running command, the Chat), made on first use as
  lab.labConsole() is, and it ends with the last brain holding it: its relay stops listening and its command stops.
  Commands run through `Outside::start_job` (all three streams piped, detached outside Windows) and stop with
  `kill_tree` (taskkill /T /F on Windows, unproven in our lab, as we have yet to test on Windows; elsewhere SIGTERM to
  the group, then SIGKILL after three seconds). The rentals' forge.mjs --status and --kill go through `run_in` with
  Node's 90-second and ten-minute limits, which are a program's, not a brain call's.
- The relay listens on 127.0.0.1 only, on a port the system picks. It forwards with a connect timeout and no
  whole-request timeout: to 127.0.0.1 or localhost over plain HTTP (chunked answers read), to an https target through
  curl with the request, headers and body in curl's config on standard input, so a tool's key never shows in the
  process list. Deliberate differences: the console's own ask (health, props, post...) has no 60-second limit, as no
  brain call may; and when a request fails, /health is asked (a connect timeout only) and the record says whether the
  server still answers, before anything is called lost.
- Node behaviour kept: help, clear, status and watch answer while running things is off; everything else is refused
  in Node's words, and a refusal shows in the Server panel (the Chat's in a turn of its own). Typed words are a list,
  never a shell; a backslash is an ordinary letter. Old buttons that say tool or model are the server and the Chat.
  The view's rental "resumed" is always false, since forgeLive's answer has no resumed. The Load window keeps its
  context and processor choice in Set up before it loads. Quotes belong to the command line, so post's JSON is typed
  inside single quotes (the help's own example, post /tokenize {"content":"hello"}, reads as unreadable JSON). While a
  command runs, a node, python or forge line goes to it as typed even with "to the command" unticked; only pods and
  kill are refused as one command at a time. hidePaths' drive-path pattern runs on past spaces to the last slash, so
  a second path on the same line goes with the first.
- Not ported, answered 501 by name: loading a brain here (lab-test.js startServer, and the preflight before it), the
  Chat's "Bob's tools" set (Node's tool table), Use Bob's brain while he has one loaded (the engine is the chat desk's,
  so it reads as not loaded), and Open rental's lists from a plan whose cards or benchmark models aren't a list. Node's
  in-memory Lab job (lab.job, a cut or a mix running in Node) is not seen, so its lab.log is not followed and STOP
  does not stop it.
- The console's day record (console/console-<day>.log) is written a second after a line, on a timer, in both; the
  parity test leaves it out of a call's files.

## Bob-Net (bob_net.rs)

Ported from server.js, share-brains.js (shareView, cleanAddress, cleanHomeAddress, Lenders.bobs), job-pick.js
(cleanJobPick), link-log.js (tailLinkLog), carry.js, glance.js and bob-net-pair.js (outgoingView).

- Node's quirks kept: Home network access reads as on unless it was switched off by a choice (homeNetOn: homeNet false
  and homeNetChosen true). The link log's line count goes through `Number(...) || 120` twice and `slice(-n)`, so 0 and
  words read 120, a fraction is cut down, below 1 reads 1 and above 500 reads 500. The Bobs a chat can be carried to
  keep their addresses as saved (not cleaned), and drop the name key when it has none. A list of Bobs that isn't a
  list, or an empty entry in it, fails in Node (TypeError); Rust answers 501 there.
- The phone door's passcode (doorOpen) is read from config.json and opened with the locked box, as Lightsmith's
  settings leave secrets out. Parity homes keep the door shut, as an open door makes Node listen on this computer's
  networks; doorOpen with a passcode is unproven in our lab, as we have yet to test it against Node.
- Cut-over (bob-net-live): the lent card's powers and the phone's glance are Node's memory (501 where they would show
  something: Lend my GPU on, Share status with my phone on).
- Writes (bob_net_writes.rs, group "bob-net-writes", cut-over): POST /api/net-chat/answer ("He answers", held while
  the brain runs as Node's netQuiet) and Node's refusals on POST /api/share-brains/wifi ("Nothing asked."). Calibrating
  the Wi-Fi or putting it back (this computer's network card) answers 501 by name, as does a body of null.

## Talking to another Bob (lenders.rs, pairing.rs, bob_net_talk.rs, bob_net_reads.rs, wire.rs, net_here.rs, door.rs)

Ported from share-brains.js (Lenders: hello, call, callAt, login, remember, nearOf and the home roads, strikes;
cleanSharePatch, saveShare, shareView), bob-net-pair.js (Pairing: hello, ask, status, finish, answer, find, tailnet,
pairWith, collect), scut-seal.js (saveLinkKey), carry.js, net-cards.js, bob-net-party.js (Introductions), links.js,
wifi-tune.js (wifiView, wifiSays), net-overlay.js (hueFor), share-card.js (homeIps, doorIps), job-pick.js and server.js's
door. Groups "bob-net-talk", "bob-net-door" and "bob-net-net" hold the same memory (lenders::Net: the hellos and the
cookies other Bobs' doors gave, the pairings, the introductions, the cards shown from other Bobs, the links read), so
they are switched on together, and only with Node no longer answering them.

- Who is calling (door.rs, wired in bob-core's routes.rs): Call.local is server.js's isLocal (a Host of this
  computer's own address from a loopback socket); Call.remote is isRemote (not local, the door open with a passcode of
  6 or more, a Host in remote.hosts or this computer's own Tailscale addresses, or its home addresses with Home network
  access on, and a socket address from loopback, Tailscale, or this home network with Home network access on).
  Call.peer is the socket's address, Call.x_bob the x-bob: 1 header, Call.foreign refuseForeign's verdict. bob-core
  passes a remote call to a Rust route only with the door's cookie (bob_auth, sha256 of "bob:<passcode>:<agentDir>",
  compared in constant time); one without it goes to Node (its passcode page and /login). The pairing door
  (/api/pair/*) comes before the cookie check, as in Node, and skips bob-core's x-bob and foreign gates, which it checks
  itself (a POST without them is 404). bob-core listens on 127.0.0.1 only, so a remote call reaches it only through a
  proxy on this computer (Tailscale serve, for one); a call to a route that waits on another Bob runs on its own thread
  so the front door keeps answering.
- Talking to another Bob goes through `wire::Wire` (plain HTTP/1.1, as Node's fetch). Its wait covers connecting and
  the answer's head only, as Node's AbortSignal.timeout does once fetch has the headers; a body then comes as it comes,
  with no whole-request limit, stopped only by its Cut. Reads wake every tenth of a second, so a stopped call ends on
  Windows too. No brain call goes through it: these are control calls (hellos, pairings, a carried chat, cards).
  `Brain::with_machine` (tests) gets a `wire::Loop`, which reaches only the fake Bobs a test routes on 127.0.0.1.
- This computer's networks (os.networkInterfaces, /sys/class/net on Linux, the computer's name) are Machine's (nics,
  sys_net, host_name), so tests fake them; Windows reads GetAdaptersAddresses, Unix getifaddrs. PowerShell, netsh,
  networksetup and tailscale are asked through Outside.
- Saving (POST /api/share-brains, a pairing's new Bob, a Bob's other road from his hello) writes config.json as
  writeConfigFile does: read with its secrets opened, the share replaced, and written back with every secret sealed in
  the locked box, two spaces, through a .part file. Lightsmith never makes a box: with none (or a stuck one) and a
  secret written plain, the save stops in Node's BoxStuck words (500), where Node would have made its box at start;
  lockSecrets false writes them as they are. The pairing's link key goes to bob-net-link-keys.json the same way (one
  space, every value sealed).
- Node's quirks kept: a Bob that fails twice is skipped for an hour (logged
  under "borrow"); a call that isn't a GET and timed out is never sent twice; a 401 signs in again once. The pairing's
  number is sha256 of the two one-time public keys, and the passcode crosses sealed (X25519, HKDF, AES-GCM), so it is
  never sent plain when both sides seal. A carried chat keeps its last 40 messages in the chat file and the rest in
  .older.json; its id is carried-<8 hex> (or the phone's own). The answer to a save shows the share as saved (Node then
  holds it as cfg.share), even where a fresh read would put a new default over it. Check links times each shared home
  road three times (600 ms each) and words it as links.js does, toFixed's rounding included.
- Answered 501 by name (not ported yet): lending a reply (/api/lend/chat) or the graphics card (/api/lend/card
  open), taking a whole job (/api/guest/jobs while Accept jobs is on, and the game check before a job), Files and
  brains (/api/net-files*, /api/bob-net/files/* past Node's refusals), Calibrate Wi-Fi, the hello of a Bob that lends,
  takes jobs or checks (his brain and queue are the engine's), this Bob's cube (the engine's loaded brains), the Bob-Net
  party and icons (Node's coding agents, rooms and a lent card). Node's Lenders.chat, pick and pickForJob (borrowing a
  brain) wait on the engine port. GET /api/bob-net/find's "live" says whether the door listens beyond this computer:
  bob-core never does yet, so it reads false where Node, listening on its Tailscale addresses, says true.

## Rented brains (rent.rs)

- The services, cards and card counts come from forge-tables.json's rent part (brain/tools/forge-tables.mjs).
- Keys are looked up as rental.js rentKeyEnv does (rooms::rent_key): never returned, logged or put in an answer. A
  model-list call sends the key in a header only, and `outside::Real` hands curl its headers on standard input
  (-H @-), so a key never shows on a command line.
- Node behaviour kept: a card named after one of an object's own names ("constructor", "toString", "__proto__") is
  kept, as CARDS[name] is truthy; its price is then the $2 fallback and its name the function's ("Object" for
  constructor, "card" for __proto__). An id written as a number or a one-item list passes the id check (it is tested as
  text) and is kept as it was. A price given as null is 0, as Number(null) is. A list saved as one object counts as a
  one-rental list. Ledger rows count toward this month by their time compared as a number (a time written as text
  counts), and a row that is null makes every answer that reads the ledger a 500. Find it for "Another service"
  reads the key from whatever variable name the request gives, as Node does. A settings.json whose rentals make
  cleanRentals throw (a null rental, null limits) is not applied at all when Node starts: loadConfig catches
  mergeSettings and uses the defaults for every setting, which config.rs now copies.
- Turning a service on in /api/rent/settings shows its privacy card first (428, settings_write::privacy_stop), before
  the "only on this computer" check.
- The parity test's file mask also hides a new 8-hex id in "current" (a new rental put in the slot).
- Untested here: Check the price and Find it against a real service's model list, and Node's plain-http model lists
  (Rust answers 501 for an address that isn't https); unproven in our lab, as we have yet to test.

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

## Games and Adventure (games.rs)

- GET /api/games is games.js Games.view with publicGame and games-plus.js publicView; GET /api/adventure is
  Adventure.view with no game at the table, GET /api/adventure/players Adventure.players. The fixed lists come from
  Bob's source through `node brain/tools/day-tables.mjs <bob>/app` (data/day-tables.json).
- Node starts with no game. The only game it can show without a POST is the one kept in games/current.json, picked up
  when "Keep an unfinished game" is ticked, so a game picked up again is always still being played (its secret word,
  answer and hidden ships stay hidden). Node writes "Picked up where we left off." into its log with the time it was
  picked up; Rust writes the same line at the time of each call. A kept chess game answers 501 (its board needs the
  chess rules, games-chess.js, not ported yet).
- "Today" for the daily puzzles is the computer's own date (dayKey: getFullYear, getMonth, getDate), from
  `Machine::local_offset`; a streak counts while its last day is today or yesterday.
- Node behaviour kept: a saved campaign without scenes or party, or with a party member that is null, empties the whole
  saved list (Node's map throws inside its try). The adventures folder's other files (characters.json, met.json,
  journey.json, journey-trophies.json) are read as campaigns too and dropped for having no id. Scores read as 0, false
  or null count as none; a words file of null gives no new words. Bob's new words count the length of whatever is
  saved for a shelf (a text's characters), and a shelf saved as a number is left out of the counts. Saved games are
  read with JSON.parse, so a byte-order mark makes them missing. Settings saved as null for games or Adventure make
  the page a 409 with Node's TypeError.
- The copies' names are clan.js copyName for adventure-1 and adventure-2 in turn (the second sees the first's new
  name). Node writes a new name to the clan roll; Rust works the same names out and writes nothing, so a name another
  page gives after that (Quarantine's reviewer) differs until the cut-over. The fresh home leaves players out for this
  reason.

## Everyday helpers (everyday.rs)

- GET /api/everyday/today is everyday.js todayCard with hands-schedules.js's Schedules.list and CheckIns.view's last
  result; GET /api/checkins is CheckIns.view with checkin-settings.js cleanCheckins; GET /api/weekly is Weekly.view;
  GET /api/everyday/profiles is Profiles.view with no people set up (Rust never answers while there are, see
  `Brain::may_answer`); GET /api/everyday/spending and spending.csv are receipts.js loadSheet, totals and toCsv, the
  sheet opened with the locked box (secret_box.rs). The schedule clock
  (schedules.js cleanWhen, nextAfter, describe) is ported whole for Hands' schedules later.
- "Today", reminders due today and a schedule's next time are on the computer's own clock (`Machine::local_offset`,
  read with localtime_r on Mac and Linux and SystemTimeToTzSpecificLocalTime on Windows), as Node's Date reads them.
  The weekly page's days are in the "timeZone" setting (Intl.DateTimeFormat): the computer's own zone, UTC and
  Etc/GMT zones are worked out; any other named zone answers 501 until Lightsmith carries the zone rules. A time that
  falls in the hour the clocks skip or repeat is unproven in our lab, as we have yet to test it against Node.
- Times Bob wrote are read as Date.parse reads ISO dates and times (a date alone is UTC, a date and time without a
  zone is local); the other forms Date.parse accepts are not ported (read as no time).
- The weather: Node gives each open-meteo.com call six seconds in all and keeps each place it found in memory; Rust
  has a connect timeout only (`Outside`) and looks the place up each time. Its error words for an answer that isn't
  JSON differ from Node's SyntaxError text. Coordinates go out as toFixed(3) writes them (a value exactly halfway goes
  away from zero).
- Node behaviour kept: a reminders file that parses to anything but a list (or nothing) makes the whole card a 500 with
  Node's TypeError words. A schedule whose "when" can't be read empties the card's schedules. A schedule's next time
  counts from its last run, else when it was switched on, else made, so it can lie in the past. The last check-in's
  findings are read as `String(f.title || f)`, so a finding with an empty title shows as "[object Object]". A missing
  rain chance (null) reads as 0, as Number(null) does. Node also renames a schedules.json it can't parse, and writes
  the time check-ins were switched on when checkins.json has none (counting from then); Rust writes neither and counts
  from the moment of each call until Node has written it.

- Spending, Node behaviour kept: a sheet the box can't open is a 500 ("locked with a key this Bob doesn't have"), never
  an empty sheet. Totals add with JavaScript's +: a total saved as text is joined on as text and read back as a
  number, a missing one makes the sum null (NaN) and the next line starts it again from 0; a missing currency or
  category is written "undefined" in the key. The CSV of a sheet with a total that isn't a number is Node's 500
  ("r.total.toFixed is not a function"). A sheet file that isn't JSON, a sheet that opens to words that aren't JSON
  or to anything but a list, and a line whose date is a list answer 501 (Node's SyntaxError and TypeError words).
  Node makes a locked box (and writes secret-box.json and the key) when it reads a sheet in a Bob that has none;
  Rust never makes one, and reads such a sheet with a closed box (the same 500).

## Files and the app (files.rs, app.rs)

- POST /api/file/info is files.js describe for each of the first 20 mentions (resolveMention, allowedFile), GET
  /api/file/peek is files-routes.js's peek, GET /api/made is made.js Made.list, GET /api/home is home.js homeView and
  GET /api/update/status is update.js updateStatus. The temporary folder is os.tmpdir() worked out from the
  `Machine`'s environment (TMPDIR, TMP or TEMP; TEMP or TMP on Windows).
- Made by Bob is sorted with Node's comparator `b.at - a.at`. An entry without a date makes it answer NaN, so where the
  rows land follows V8's own sort (TimSort: the first run, then binary insertion), which `games::js_sort` now follows;
  a list longer than 63 is sorted as one run, which only differs from V8 for a comparator that contradicts itself.
- Node behaviour kept: a made.json entry without a path makes the whole list a 500 with Node's TypeError words (a
  null entry gives a different TypeError). A date saved as text is compared as a number. A painter picture that is
  not on the list is dated by its file time. A mention with a malformed %-escape makes /api/file/info a 500 ("URI
  malformed"). The peek reads at least one byte (a negative max reads one), and a character cut in half at the end is dropped.
- Node's updateStatus also writes the "didn't start within 8 seconds" error back into update-status.json; Rust only
  reads, so the answer is the same. A status with no start time counts from Date.parse("0"), which Node reads as the
  year 2000 on the computer's own clock.
- canMove on the home page is whether Bob's own window can move the home (Electron); Rust gives false, as Node does
  with no window.
- The parity harness now also hides the percent-encoded temporary folder (the /api/file?path= links).

## Raw answers (files.rs, wave.rs, chat_export.rs, storybook.rs)

- A file, a picture and a thumbnail go out as server.js serveFile sends them: the type from Node's TYPES table by the
  file's extension, send()'s two headers and the route's own (the sandbox for /api/file, a day's cache for /api/thumb).
  /images/<name> is a prefix route (`Route.path` ending in "/*"); Node's URL parser works out "." and ".." in the path
  before routing, the Rust table does not, but the name is cut to its last part either way, so nothing outside the
  output folders is reachable.
- Thumbnails: Node shrinks pictures with its window's image code (Electron), so a Bob without the window, and
  Lightsmith, answer 404 for a picture until one is in the cache; a clip's thumbnail comes from FFmpeg (BOB_FFMPEG,
  Bob's own copy, the PATH) as Node runs it. When FFmpeg fails, Node's words carry its error output and Rust's do not
  (the 404 is the same). The cache name lower-cases the path with Rust's Unicode rules, which differ from
  JavaScript's for a few letters (unproven in our lab, as we have yet to test, on such names).
- Songs: wave.rs is wave.js; Node keeps each answer in memory until the file changes, Rust reads it again.
- Saving a chat: the PDF is chat-files.js toPdf byte for byte. NFC is not carried, so a chat whose words hold
  combining marks (or other characters NFC changes) answers 501 for a PDF; Markdown and JSON need no NFC. The file
  name's NFKD comes from Node's own tables (data/rest-tables.json fileNfkd, rest-tables.mjs). The parity test masks
  the day and minute a chat was saved ("masks" in cases.json).
- Node behaviour kept: a song's details saved as text spread into the answer letter by letter ("0": "w", ...), and
  ones with an "ok" key replace ok. A Made list entry without a path makes /api/song a 500 with Node's TypeError, even
  for a song that is not on the list. The storybook keeps scenes whose time is no later than a log line before it, so a
  scene with no time comes first; a storybook asked for with a malformed id is Node's 404 "no". The spending sheet's
  plain copy starts with a byte-order mark and is written with its own headers (no nosniff).
- Not ported: Node packs text answers with gzip when asked (pack-send.js); bob-core sends them whole.

## Rooms (rooms.rs)

- GET /api/telegram is telegram.js telegramView, GET /api/coding-agents is coding-agents.js CodingAgents.view with
  hooksConnected. The token is looked up as rental.js rentKeyEnv does (BOB_RENT_KEYS and BOB_KEYS for test Bobs, the
  environment, the locked store, ~/.config/bob/env on Mac and Linux); Windows' registry lookup for a key set after Bob
  started is not ported (unproven in our lab, as we have yet to test on Windows). A program is found on the PATH as
  findOnPath does (PATHEXT on Windows, the bare name only for .exe, .cmd, .bat and .com).
- Node behaviour kept: a coding agent's kind is looked up on a plain object, so "constructor", "toString", "__proto__"
  and Object's other own names count as kinds ("constructor" is shown as "Object"); a kind written as ["claude"] is
  Claude Code. An id or a "then" that is a number of twelve digits is kept as a number. An agent saved as working shows
  stopped, "Bob was closed while it worked". Repeated names get "-<count so far>". `here` is always true: the check is
  for 'android', which platform.js OS never gives. A hooks entry that is text, or a null in an event's list, makes
  Node's check throw, which counts as not connected.
- Node gives an agent with a missing or malformed id a new random one when it reads the file at start and keeps it;
  Rust makes a new one on each call until Node has written the list again.
- The parity harness starts Node with BOB_RENT_KEYS=off and CLAUDE_CONFIG_DIR in the copied home, and gives Rust the
  same, so keys and Claude Code's settings never come from the computer running the test.

- GET /api/email-account is email-account.js accountView for the owner: the email fields of more-tools.js
  cleanMoreTools, email-send.js smtpFor (its list of known servers) and whether an app password is saved
  (secret-box.js keyValue: Bob's own environment, then the locked store). Node behaviour kept: the reading server's
  name keeps its capitals (only the sending server is worked out in lower case).

## The locked box (secret_box.rs, crypto.rs)

- secret-box.js: a sealed value is "bobsecret1:" and base64 of iv (12) | tag (16) | AES-256-GCM text, with "bob
  secret box" as additional data. The box key comes from the keeper secret-box.json names: Windows DPAPI
  (PowerShell, the kept value on stdin), the Mac Keychain (/usr/bin/security), the Linux Secret Service
  (secret-tool), or the key file ~/.config/bob/secret-box-<id>.key, with id the first 16 hex of sha256 of the
  settings folder. Each keeper's program is run once per opening, as Node runs it; a keeper this
  system doesn't have, or one that hands nothing back, leaves the box stuck and every sealed value reads as empty,
  as in Node. The DPAPI, Keychain and Secret Service keepers are unproven in our lab, as we have yet to test them on
  each system; the key file is tested on every system.
- Lightsmith never makes a box, starts a new one or seals anything: those write the system's key keeper and stay
  Node's. With no secret-box.json the box is closed. The box is opened once and again only when secret-box.json
  changes (Node opens it at start and when Settings starts a new box). Under BOB_TEST=1 Node keeps a test Bob's key
  in memory only, so nothing sealed on disk opens; Rust does the same.
- The passcode lock's key (lock.js unwrapKey: scrypt of the passcode in NFC form, N 2^14, r 8, p 1, then AES-256-GCM
  with no additional data) and vault.js files ("BOBVAULT1\n", iv, tag, text) are ported and unit-tested; a passcode
  that NFC would change is refused (Rust carries no NFC tables). Rust still never answers while the lock is on.
- AES-256, GCM, HMAC-SHA-256, PBKDF2, scrypt and Node's lenient base64 and hex readers are written out in crypto.rs
  (no crates offline), each checked against vectors made with Node 22 and Bob's own modules, with made-up keys only.
  The key is wiped when a box is dropped and never printed: its Debug shows only whether there is one.
- Keys are looked up as rental.js rentKeyEnv does, with the locked store's values opened. Node reads a key it can't
  open as empty, and so does Rust. `config::key_saved` (GET /api/settings) still counts a sealed key as there, as
  before; unproven in our lab, as we have yet to test whether Node's settings say the same for one its box can't open.
- GET /api/backup is backup.js backupView: keysHere counts as gatherKeys does (Bob's list of key names, the names his
  settings use, every name saved; a value over 4096 characters or with a line break is left out; the phone passcode
  of six or more characters; each connected app's environment values, opened). The phone passcode is read from
  config.json and opened (Rust's settings leave secrets out).
- Node at start locks plain secrets in place (config.json, keys.json, mcp-servers.json, which it also cleans);
  Lightsmith leaves that to Node, and the parity homes hold nothing plain where Node would rewrite it.
- The parity harness gives each home with a box-key.txt (tools/box-homes.mjs writes them) a key file under the
  copy's root, which stands in for the user's home folder for Node (HOME, USERPROFILE) and Rust (`Machine::home_dir`),
  and starts both without BOB_TEST and with BOB_KEYS=store, so keys come from the copy's locked store alone.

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
- painter_run.rs runs sd-cli once (`paint_cli`, Node's 300 or 1800 second limit, its error words; Node keeps the
  last 4000 characters of both outputs as they come, Rust has them one after the other) and starts sd-server
  (`SdServer::load`: sd-server-args.txt and sd-server.pid written as Node writes them, /sdcpp/v1/models/status asked
  every 0.4 s with a connect timeout until it says ready, Node's codes and words for an old build, a load error, an
  empty start, a death while loading and the load limit; stopped on any failure).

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
It came back once more since (the brains home's GET /api/models: Node gave no "llm" under one picture model's
"located", which the recording has) and did not repeat in the next four runs.
