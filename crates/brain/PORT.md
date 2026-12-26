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
- Thinking per step goes by Bob's Effort table of 14 Dec 2026 (src/agent/MAP.md, "The steps of a turn"). No thinking
  budgets.
- With a Node brain behind bob-core, Rust answers only while the home has no passcode lock and no people's profiles
  (`Brain::may_answer`). With none, the lock and the people are Rust's own: people.rs `door`, in front of every route.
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
| 2 | engine | Lamplight start/stop, health, model load | cut-over: command line and Lamplight keys match Node on 16 starts and 6 engine picks (tests/engine_args.rs), start/health/stop/crash restart against a fake server (tests/engine_life.rs); hot experts (engine/hot.rs), step fit (engine/step_fit.rs: loaded again at a smaller step, switched in place after a short load; not the early stop on the fit's plan) and the second brain's place on the card (server.rs beside_place) ported, tests/engine_leftovers.rs; shared graphics and Bob-Net spread not yet ported |
| 3 | agent | POST /api/chat, /api/approve, /api/stop, GET /api/events: the agent loop, tools, Effort workflows | cut-over, wired: `--rust agent` sends the three POSTs to the Rust desk and bob-core streams /api/events itself (one frame per event, Bob's state and the waiting cards first, the 20 s beat, a closed window dropped); crates/core/tests/agent.rs runs a turn through the front door against the fake model server |
| 3 | agent: requests | the /v1/chat/completions bodies of a turn, every Effort (src/agent, MAP.md) | ported for a default home and Web search (the link opened first, Facts first): 170 requests in 60 recorded cases byte-identical, 7 web cases more, 7 more Max steps deliberately without thinking, 17 cases replayed only live (tests/prompts.rs); unported settings refused by name |
| 3 | agent: live loop | POST /api/chat, /api/approve, /api/stop, /api/events, GET /api/queue and POST /api/queue/{cancel,retry,pause,resume,move,remove,clear}, GET /api/turn-changes, POST /api/turn-undo, POST /api/setup/answer (src/agent/live.rs, stream.rs, run_tools.rs, file_tools.rs, together.rs, stop_words.rs, handoff.rs, turn_changes.rs, chats.rs, self_help.rs) | cut-over: 78 recordings replayed live with the same requests, turn events, saved chat, older file and Undo records (tests/live.rs: every Effort and a mix of them in one chat, the core tools, write_file and edit_file with their diff cards, Allow all, the combined card with some steps ticked, reminders, search_files, show_made, offer_setup for a setting and for something to download, bob_help, Stop on a card and mid-reply, Pause and Resume, stop, wait and wrap words, Undo, history trimming, jobs picked up from the last run, a slow healthy server, Sum up and carry on, Tidy up now, a Set it up card answered), with queue.json, the queue events, the status line and the wake after a job as Node's; left: park for Gaming, mid-job messages and the rest in MAP.md |
| 4 | models | GET /api/models, /api/roles, /api/hardware, /api/models/caps, /api/idle, /api/presets, /api/cloud | ported, parity on 2 brain homes (brains, brains-ollama) and every older home. /api/models and /api/idle are cut-over (Node's downloads, last folder scan, quiet time: quietForSeconds counts from each brain's own start or last POST, unit-tested); /api/roles, /api/models/caps, /api/presets, /api/cloud and /api/hardware read only files, Ollama and the `Machine`, so they can switch on now |
| 4 | catalog | GET /api/catalog/latest | ported, parity-tested; cut-over: checkedAt, ok and why are the last check this brain made while it runs (Check now, POST /api/catalog/latest in model-writes); before one, the never-checked answer. Node's daily check stays Node's |
| 4 | setup | GET /api/engines/check, /api/capabilities | ported, parity-tested; can switch on now (they read files and run `<engine> --help`). Bob has no GET /api/setup routes |
| 4 | ctx | GET /api/brain-ctx | ported, parity on 3 place homes; can switch on now (reads the brain files' headers, the engine's --help, Ollama and the `Machine`) |
| 4 | place | GET /api/brain-place, /api/guppi-cal | ported, parity on 3 place homes; cut-over: job, busy and run are Node's Lab job in memory (Rust gives nothing running) |
| 4 | speed | GET /api/speed-test, /api/pc-check | ported, parity on 3 place homes, Check this PC's Windows facts unit-tested; cut-over: running is Node's brain.speedTesting, and Check this PC leaves Node's own engine and painter (by process id) out of the other apps on the card |
| 4 | speed-log | GET /api/speed-log | ported, parity on 3 place homes; can switch on now (reads speed-log.json) |
| 4 | releases | GET /api/engines/latest | ported; parity on the answers made before GitHub is asked (no such engine, no build for this computer), the GitHub part unit-tested with a fake; can switch on now |
| 4 | voice | GET /api/talk, /api/voice/samples (voice.rs) | ported, parity on 2 voice homes (Kokoro, Piper and Chatterbox set up, samples saved and shipped, xAI picked with a key; nothing set up) and 5 older homes; can switch on now (Node reads settings, keys.json and the voice files on each call) |
| 4 | voice-run | POST /api/transcribe, /api/talk/hear, /api/speak, /api/talk/say, /api/voice/sample (voice_run.rs, voice_talk.rs, runner.rs, engine/ears.rs) | ported, cut-over (the Kokoro or Chatterbox worker and Bob's own ears are kept in memory by whichever side starts them): whisper-cli, Piper and the worker run through `Outside` with fakes in unit tests (heard, read aloud, kept between sayings and stopped after ten quiet minutes, failing in each of Node's ways); parity on 2 voice homes and a voice-run home (no ears, whisper-cli missing, no voice set up, samples saved, shipped and unknown). Bob's own ears (his engine hearing, the default on a Mac: a small Lamplight on the processor, started on the first recording and stopped after ten quiet minutes or when Gaming is on), Ollama's hearing, an address in config.json and Talk with Bob through xAI (with Bob's own way taking over when xAI fails) are web calls through `Fetch`, unit-tested with fakes (voice_talk.rs) |
| 4 | voice-writes | POST /api/talk (talkWithBob, talkCloud, talkCloudVoice, the xAI key), /api/voice/samples/clear (voice_talk.rs) | ported, parity on the voice home (switches cleaned, xAI's privacy card first, then confirmed; samples made here forgotten). Can switch on now (settings.json and keys.json, read fresh by Node on each call). The xAI key is saved sealed with Bob's locked box; a home with locked secrets on and no box yet answers 409 (Node makes a box there; making one is the safety slice's) |
| 4 | hands | GET /api/hands (hands.rs) | ported, parity on 2 Hands homes (folders offered and allowed, recipes, file jobs and runs, tools Bob made in every state, tool packs, 20 connected apps with hands-run.js checkCommand's refusals, Sort and rename examples; everything off with the limits lifted and a file job Node can't read) and 3 older homes; cut-over: what is running, the made-tools sandbox check and the started connected apps are Node's memory (Rust gives a Bob that has started nothing) |
| 4 | hands: schedules | GET /api/hands/schedules | not started: the next run is worked out in the computer's own time zone, which `Machine` does not carry yet (as for rent), and Node renames a schedules.json it can't read while answering |
| 4 | hands: tools and packs | POST /api/hands/{mytools,packs,sandbox} (hands.rs post_mytools, post_packs, post_sandbox) | ported; unit test in hands.rs; the sandbox is the app's own JavaScript engine, QuickJS, with no Node (agent/sandbox.rs, data/jsbox/core.js). Switching a pack on that can't be answers 409 (Bob: a 200 note) |
| 4 | settings: code copy | POST /api/self-work/copy (code_copy.rs) | ported; unit tests in code_copy.rs with a stand-in Git. Uses the computer's Git and says how to get it (Bob fetched his own Git); Bob's own app as a repository isn't offered |
| 4 | hands: writes | POST /api/hands/{settings,stop,stop-all,hold,quick,undo,recipes,selftest,pwned,run-recipe,mcp,browser}, POST /api/hands/schedules | not started (cut-over: Hands' running commands, MCP apps, the Windows task) |
| 4 | lab | GET /api/lab/recipes, /api/lab/measures, /api/lab/brain-scores, /api/lab/runs (lab.rs) | ported, parity on 2 Lab homes (lesson sets of every kind, Challenges scores old and new, measurements, step runs; the Lab off) and 5 older homes; can switch on now (Node reads these files on each call) |
| 4 | lab-live | GET /api/lab/learn, /api/lab/guard, /api/lab/lessons | ported, parity on the same 7 homes; cut-over: ready, why, wake, busy, brain and ctx are the brain Bob has loaded (learnBrain), read from the chat desk's link (lab_learn.rs); with the agent group off, Rust gives Node's answer with no brain loaded |
| 4 | lab-live: diffusion | GET /api/lab/diffusion (lab_pages.rs) | ported, parity on 2 diffusion homes (the runner in Brain Engine's folder; brains of the diffusion kinds in any case, others and a file that isn't GGUF left out; the Lab off, 403) and the fresh home; cut-over: now (what is writing, or was last) is each server's own memory (lab_diffusion.rs holds Rust's on the Lab), and Node lists the brains its shop held at start |
| 4 | lab-pages | GET /api/lab/steps, /api/lab/protocol, /api/lab/pipelines (lab_pages.rs) | ported, parity on 2 Forge homes (the Forge found with its scripts, lesson sets cleaned or not, a step job, a protocol job with its log, pairs and sweeps; the Forge named but missing; saved pipelines running, done and not started, with runs older and newer, skipped steps, a step name Bob doesn't know, rented steps packed into blocks, score charts, costs, a pipeline and a run written with a byte-order mark, files that aren't pipelines); can switch on now (Node reads these files on each call) |
| 4 | lab: the Lab page and the Playground | GET /api/lab, /api/lab/senses, /teach, /best, /plus (lab_view.rs) | ported, parity on lab-brains (brains made of experts, dense, with their own guesser, full size, a reader, files that aren't brains or are empty, a Lab-made brain; runs, recipes, own packs, scores, ladders, scans, the queue, the check after engine updates, taste-test pairs, before-and-after and safety results, attached readers, the teaching kit), the forge homes (senses), fresh, lab and lab-off; cut-over: the run list, the job and the queue are held by the Lab in Rust (read from their files on first use, as Node reads them at start), the full-size download is Node's memory (Rust shows none), and cardGB is the card Node's hardware scan found at start (Rust reads the settings only) |
| 4 | lab: Playground reads | GET /api/lab/context, /turbo, /watch (lab_view.rs) | ported, parity on the same homes; can switch on now (Node reads these files on each call) |
| 4 | forge | GET /api/lab/forge, POST /api/lab/forge/card (forge.rs, lab_library.rs); GET /api/lab/forge/watchdog (forge_ways.rs, new in Lightsmith: the rental watchdog's files) | ported (the four rented ways' cards differ from Node on purpose: forge_ways.rs), parity on 3 forge-tab homes (the Forge with plans of every shape, logs with keys in them, made Bobs, keep files, mixed and plain lesson sets, a run on record that stopped; the Forge named but missing with a lesson set holding a null lesson; the Forge with its import and senses scripts and nothing made yet); can switch on now for a Lab whose run is not on record: Node reads these files on each call. A run whose process id is on record, or whose run record still says running, answers 501 (Node's process in memory). The rental key is looked up as rent does (rooms::rent_key) |
| 4 | forge-writes | POST /api/lab/forge/{plan,save,allow} (forge.rs) | ported, parity on the same homes (every brain source, lesson sets with parts ticked off, ways of teaching, targets, surgery edits, caps, saved and refused plans, the start switch); off by default (cut-over group). POST /api/lab/forge/{start,stop} are Lightsmith's own (forge_run.rs: the Forge in model-lab/ started and stopped from the Lab, the run's process checked on each view); POST /api/lab/forge/hf is ported (lab_hf.rs forge_hf, see the lab-jobs: write, build, teach row) |
| 4 | lab-writes | POST /api/lab/mode, /api/lab/recheck, /api/lab/pipeline/save, /api/lab/pipeline/skip (lab_writes.rs) | ported, parity on the forge home (Pro and Simple, the recheck switch with a value that is not true, pipelines with no name, no steps, unknown steps, a first step taking from the one before, key-named fields and key-shaped words left out, saved again keeping when it was made; skipping and unskipping steps, a step by its digits, steps past the end, no step, no pipeline, and a pipeline whose steps are text); off by default (group "lab-writes"). Node behaviour kept: the skip answer lists the skipped steps in the order they were added while the file keeps them sorted; the skip file is spaced by one and the save by two; a pipeline file with no slug is written again as pipelines/undefined.json; a pipeline whose steps are text counts each letter as a step |
| 4 | lab-writes: file jobs | POST /api/lab/recipe, /save, /compare, /engine, /forge/allow, /mypack/import, /mypack/delete, /challenge/log, /set, /set/remove, /ladder/delete, /use (lab_jobs.rs) | ported, parity on the lab-jobs home (74 answers: recipes cleaned every way and saved over one of the same name, Save as Markdown, CSV, JSON and a picture, Compare of two and three records with and without a saved copy, the engine pick, the Forge switch, packs with every kind of check and every problem, a Challenges log read and saved, the lesson viewer's search, filters and pages, lessons taken out by key and by file, ladders deleted, Use in Bob for a plain, a mixed and a refusals-out brain); off by default (group "lab-writes", cut-over: /challenge/log and /use read the run list Node holds in memory). See "The Lab's file jobs" below for the Node behaviour kept and what answers 501 |
| 4 | lab-dials | POST /api/lab/dials, /api/lab/dials/{estimate, name, clear, fill, drift, jobs, sweep/plan, sweep, save} (lab_dials.rs, lab_dials_run.rs) | Lightsmith only, no Node counterpart (so no parity test): the Quality dials (pieces, assembly, quick drift, quick jobs, sweeps, save), tested in tests/lab_run.rs (`quality_dials_*`); off by default (group "lab-dials") |
| 4 | lab-filter | POST /api/lab/filter, /api/lab/filter/mark, /api/lab/filter/never-train (lab_filter.rs) | Lightsmith only, no Node counterpart (so no parity test): the lesson filter, hand review and never-train mark, tested in tests/lab_filter.rs; off by default (group "lab-filter"). Its guards also add problems to the Forge plan, Make a brain recipes and the protocol's Pairs step, only when a set is marked never train or held-out jobs are listed, which a Node home never has |
| 4 | lab-jobs: stopping | POST /api/lab/stop, /peek/stop, /step/stop, /protocol/stop (lab_jobs.rs; /peek/stop in lab_peek.rs; /step/stop and /protocol/stop in lab_steps.rs) | ported with nothing running, parity on the lab-jobs home; cut-over (group "lab-jobs"): /peek/stop lets go of the engine the Lab holds, and /step/stop and /protocol/stop end the script the Lab holds (tests/lab_run.rs) |
| 4 | lab-jobs: the job runner | POST /api/lab/start, /api/lab/stop (lab_run.rs, lab_cut.rs, lab_quiz.rs) | ported, tested with fake engines (tests/lab_run.rs: a make job from start to its measurement records, Stop while a program runs, a program that fails, a server only on the processor and one that never starts, the checks before a job, Try it first, a coverage cut folded) and the cutters byte for byte against Bob's (cut, fold at F16 and BF16, a reader without sight or hearing, the busiest experts); cut-over (group "lab-jobs"): the run list and the one job are held in memory as Node holds them. See "The Lab's job runner" below |
| 4 | lab-jobs: Challenges and the ladder | POST /api/lab/challenge, /ladder, /ladder/ask (lab_packs.rs, lab_challenge.rs, lab_ladder.rs) | ported, tested with fake engines (tests/lab_run.rs: the checks before a challenge, a run of many packs with an own pack, the guard with an own refusal lesson and llama-bench, a wobble run and a stopped one, a ladder with its perplexity and its question, a ladder stopped and its checks); cut-over (group "lab-jobs"). See "Challenges and the ladder" below |
| 4 | lab-jobs: free steps, the protocol, pipelines | POST /api/lab/step/run, /protocol/run, /pipeline/go (lab_steps.rs; /step/check and /protocol/check now share its plans) | ported, tested with a fake Node (tests/lab_run.rs: a scrub with its run record, index entry and write.json, one at a time, Stop, a script that fails; the scripts ending with the brain; a cleaning adopted, pairs, the sweep's checks, a protocol step stopped; a pipeline that hands on through "@prev", waits for a page and a rented card, and one whose step before made no lessons); cut-over (group "lab-jobs"). See "Free steps, the protocol and pipelines" below |
| 4 | lab-jobs: Peek inside, the switch, the usage map | POST /api/lab/peek/ask, /peek/switch, /peek/stop, /usage/start (lab_peek.rs) | ported, tested with fake engines (tests/lab_run.rs: a question with a mask, a count of experts per word and a tally, the engine held and asked again, let go on Stop, after its idle while, by another job and when the brain stops; the checks and an engine without the trace; experts switched off in a brain file and back on byte for byte; a usage map with Try it without, and one stopped); cut-over (group "lab-jobs"). See "Peek inside, the switch and the usage map" below |
| 4 | lab-jobs: the home ways | POST /api/lab/home/start, /api/lab/refusals/try (lab_home_run.rs, lab_merge.rs) | ported, the writers byte for byte against Bob's on small GGUF fixtures (tests/lab_run.rs "the home ways match Bob's", tests/golden/lab-merge.json: an even mix, a lean all the way, smooth blends in F16, BF16 and F32 and of a brain with itself, keep what each changed in F16 and BF16, stacks of one and two brains, the refusal direction taken out of the strongest, the middle and every layer, and the refusals); the jobs tested with fake engines (a mix and a stack to their measurement records, the refusal habit taken out with llama-cvector-generator failing on the card, Try it first with its control vector, one stopped, and the checks); cut-over (group "lab-jobs"). See "The home ways as jobs" below |
| 4 | lab-jobs: a lesson set as a zip | POST /api/lab/set/export (lab_export.rs) | ported, tested (tests/lab_run.rs: a lesson set exported, its check, the folder and zip-already-there refusals; the scrub rules and the zip parts as unit tests); cut-over (group "lab-jobs"). See "A lesson set as a zip" below |
| 4 | lab-jobs: the lesson builder's survey | POST /api/lab/build/survey (lab_survey.rs) | ported, compared answer for answer with Bob's surveyBuild (tests/lab_survey.rs, tests/golden/lab-survey.json: a folder of text, web pages, Markdown, a log, duplicates, every held-back rule, skipped kinds and hidden, lock and system files; chat logs from ChatGPT with and without a branch, Claude, Open WebUI, Bob, a .jsonl of several shapes, transcripts and files that aren't chats; 44 documents with and without LibreOffice, read through a fake Python with a spreadsheet, a refusal, a missing bridge, a silent stop, no words and too few, and the four past forty counted by size; items picked one by one with skills named by numbers and like JavaScript's own members; one item not in a list; nothing; no kinds), the helpers checked to end one at a time and nothing written; cut-over (group "lab-jobs"). See "The lesson builder's survey" below |
| 4 | lab-jobs: the job queue and the check after engine updates | POST /api/lab/queue, the queue's 20-second timer and lab-recheck.js recheckTick (lab_queue.rs) | ported, tested with fake engines (tests/lab_run.rs: entries added, moved, removed, paused and cleared; a challenge started from the queue with Bob's brain let go, followed to its end; a queued fNRI scan failing by name and a ladder that can't start, the queue going on; the Lab page showing the queue as held; the check after an engine update taking its baseline, queueing the quick quiz for the main brain, waiting for quiet and closing when its entry is gone; the timer started once, looking on its own and ending with its brain); cut-over (group "lab-jobs"; bob-core starts the timer when it runs that group). See "The job queue" below |
| 4 | lab-plans | POST /api/lab/plan, /estimate, /write/plan, /build/plan, /ladder/plan, /step/check, /protocol/check (lab_plans.rs) | ported, parity on 2 plan homes (lab-plans: brains made of experts at full size and as running files, one that groups its experts, dense ones, a reader that sees and hears and one that only sees, a file that isn't a brain, lesson sets of several skills and one, a set the sweep can score and sets it can't, a Forge with some of its scripts, a Lab brain whose name is taken, past runs and rented runs measured; lab-plans-bare: no engine, no Forge); off by default (group "lab-plans", cut-over: the estimate reads the run list Node holds in memory). See "The Lab's plans" below |
| 4 | lab-plans: usage | POST /api/lab/usage, /peek (group "lab-plans"), /recipes/apply, /peek/keep (group "lab-writes") (lab_usage.rs) | ported, parity on 2 usage homes and the bare plans home (lab-usage: a brain made of experts with a saved usage map of three things, a full-size one whose router has a bias and a note of experts switched off, tallies with no brain, a null brain, no things and a byte-order mark, a dense brain, a file that isn't a brain, an engine whose build reports its experts through the library beside it; lab-usage-old: an engine build that doesn't, a switch note of another version; lab-plans-bare: no engine, no lesson sets); off by default (cut-over: Peek inside's live switch reads what Node learned from its last question). See "The usage map read back" below |
| 4 | lab-plans: home ways, guard practice | POST /api/lab/home/plan (group "lab-plans"), /guard/save (group "lab-writes") (lab_home.rs, lab_guard.rs) | ported, parity on the lab-home home (relatives of one full-size brain to mix and stack, brains that differ in kind, height, vocabulary and in keeping one setting per layer, a big one, a running file, a file that isn't a brain, a Lab brain whose name is taken and a file already there; every way to mix, ranges to stack of every shape, the refusal habit with every switch; lessons saved with and without a system line, settings and styles) and on lab-plans-bare (no engine); off by default (cut-over with the Lab's other plans and writes). See "The home ways and guard practice" below |
| 4 | lab: jobs | POST /api/lab/* (none left) | in progress (slice 13, three threads: see docs/handoffs/lab-routes-rust.md). library/add, guard/chat and learn/* are ported (lab_learn.rs, lab_library_add.rs), and so are senses/* (lab_senses.rs), turbo/* (lab_turbo.rs), context/* (lab_context.rs), diffusion/{try,stop} (lab_diffusion.rs), full/* (lab_full.rs), lessons/*, plus/*, watch/*, write, mistakes, build, build/sample, forge/hf, teach/* and best/* (rows below); forge/plan, forge/card, forge/save are the forge rows above, and forge/start, forge/stop are Lightsmith's own; the rest of the Lab's jobs are ported: see the lab-jobs rows above |
| 4 | lab-jobs: Learn > Lessons | POST /api/lab/lessons/{try,done,reset} (lab_learn.rs) | ported, tested against a fake engine (tests/lab_learn.rs `lessons_try_it_and_progress`: every kind of Try it (tokens, next-word odds, two tries cold and hot, how much context a text fills, three chat turns: two instructions, thinking off and on, a tool call; the loaded brain's numbers and its file's header read from a small GGUF), a lesson that opens a page, one that doesn't exist, marking done and not done, reset, and Lessons off); cut-over (group "lab-jobs"): "the brain Bob has loaded" is the brain Lightsmith's engine holds, and its file is found as llamacpp.js resolve finds it (place.rs Look::gguf_of). Node counts a Try it as use of the brain (engine.active) so Keep Bob light doesn't let it go mid-lesson; the Rust engine has no such count yet, so a Try it during an unload can fail with the engine's words |
| 4 | lab-jobs: My Lab's extras | POST /api/lab/plus/{switch, pick, question, before-after, taste/plan, taste/start, taste/forget, judge/plan, judge/start, before-after/start, safety/start, again, recipe/share, recipe/load, clean/plan, clean, clean/undo} (lab_plus.rs) | ported, tested with fake engines (tests/lab_run.rs `my_lab_extras`: the switches saved and refused from another device, a question saved once, Run again for a make job and a challenge, a recipe shared without files and loaded back with its scores, a set cleaned of an exact and a near repeat and put back, a taste test of three questions and its picks, a judge check that flips every time, Before and after of a finished Teach it, a Safety check of a brain that answers everything); the repeat finder (lessonWords, word triples, FNV and MinHash with 16 bands of 4) as unit tests; cut-over (group "lab-jobs"). Divergences: which side a taste-test answer shows on is picked by a fresh RandomState hash, not crypto.randomInt; a body field of the wrong type gives this module's words where Node throws a TypeError |
| 4 | lab-jobs: fNRI | POST /api/lab/watch/{view, read, start, targets, weights, delete} (lab_watch.rs); the queue's watch starter (lab_queue.rs) | ported, tested with a fake Brain Engine (tests/lab_run.rs `fnri_scans`: the page with and without a brain, a scan of a skill and the person's own questions, again with experts switched off and with a dial, blocks kept for training, the weight map and the difference from another brain, cached beside the scans, delete refused from another device and read allowed); cleanRecording, specialise, inWords, say, cleanDials, cleanKeep, the row samples and the F16 reader as unit tests; cut-over (group "lab-jobs"). The traced answer is streamed with a connect limit and the /health check while the engine is quiet (Node gives it five minutes whole). The block readers (F32, F16, BF16, Q4_0 to Q8_0, Q2_K to Q6_K) give the same numbers as lab-weights.js unpackRow on the same bytes (tests/golden/weights-unpack.json, unit test `block_readers_match_bob`). Unproven in our lab, as we have yet to test on a real brain |
| 4 | lab-jobs: Best answers | POST /api/lab/best/{plan, start, use, parts} (lab_best.rs; GET /api/lab/best is lab_view.rs) | ported, tested with fake engines and a fake trainer (tests/lab_run.rs `best_answers`: the plan and its checks (a brain judging itself, a judge that isn't bigger, a parts list from fNRI), a job of 20 questions answered twice each, judged both ways round, taught best answers and pairs, folded, the 5 held-back questions asked again; Use in Bob; parts readable from another device, the rest refused); the checker, parseScores, steadyScores, pick, holdBack and cleanTargets as unit tests, checked against Bob's on the same inputs; cut-over (group "lab-jobs"). Divergences: answers and judging are streamed with a connect limit and the /health check (Node gives each chat ten minutes whole); a Hugging Face question file is fetched with the person's HF_TOKEN, as Teach it does |
| 4 | lab-jobs: write, build, teach | POST /api/lab/write, /mistakes, /build, /build/sample, /forge/hf, /teach/{plan,start,rented,use,trainer,trainer/remove} (lab_write.rs, lab_build.rs, lab_teach.rs, lab_hf.rs; plans shared with lab_plans.rs) | ported, tested with fake engines (tests/lab_run.rs: a lesson set written by a teacher, lessons from my mistakes, lessons built from my files with the sample, a brain taught here with its fold and squeeze, teach plans and the trainer pack; Hugging Face is a fake hub, nothing uploaded, nothing rented). Divergences: lessons are written through Lightsmith's own front desk on a stand-in home, not a throwaway Bob, so the lesson wording is Lightsmith's; /forge/hf is only the look-up, as in Node (uploads stay in the Forge's rented runs behind the standard quant-name guard). /teach/rented only saves the plan into the Forge's plans, as in Node; it rents nothing. Not yet checked in the app |
| 4 | lab: Forge console | GET /api/lab/console, /api/lab/console/choices; POST /api/lab/console/{send,stop,clear,newchat,load,setup,decide,answer,button,allow,hold,tojob,usebob,rentals,rental/plan,rental/end,rental/endpod,rental/takeover} (lab_console.rs, lab_console_relay.rs, lab_console_rent.rs) | ported, cut-over (group "lab-jobs": the record, the model loaded here, the relay, the running command, held requests and the Chat are held by the Lab in memory, as Node holds them). Tested end to end through the routes (tests/lab_console.rs: a fake Node that plays the Forge and a fake model server; commands and their refusals, typed input, Stop, the rental key only for the Forge, load and unload, the relay's record with keys hidden, Hold with fix and drop, the Chat streamed and with a tool call answered, buttons, targets, logs followed, another device's view, STOP and END RENTAL, rented GPUs looked for, taken over and ended, Open rental's plan and card) and unit tests in each file. No test contacts a real rental or spends money. Done differently on purpose: the server side's own asks (health, props...) have no 60-second whole-request limit (connect limit only); the Load window's engine lines stream into the Server panel from Lightsmith's own start (Bob's lab-test.js startServer) |
| 4 | rent | GET /api/rent (rent.rs) | ported, parity on 6 rent homes (rentals of every service and card, a card named after an object's own names, repeated and broken rentals, limits as text, a ledger with rows this month and before, times and dollars as text, rows that aren't rows; switches, limits and lists of the wrong shapes; a null rental, null limits and a null ledger row; a locked-box home whose key a rental names); cut-over: the machines running, the leftovers found at start, the Hire it approval and the ledger are Node's memory (Rust gives a Node that has hired nothing since it started). A saved rental without a good id answers 501 (Node gives it a new random id on every read) |
| 4 | rent-writes | POST /api/rent/{settings,add,find,price,edit,remove,stop,stop-leftover,check,answer,forget} (rent.rs) | ported, parity on the same homes (each privacy card before a service goes on, adds refused and made with and without the slot, Find it and Check the price without a key or at a plain address, edits refused and made, removing the slotted rental); off by default (cut-over group). Find it and Check the price ask the service's model list through `Outside` only with that service's key (unit-tested with a fake; tests never reach a service). Rust starts and stops no machine: Stop answers with nothing stopped, Stop on a leftover answers 404, Look again answers 501 when a machine service is on with its key (Node asks the service), and the Hire it card is always too old (the cards are made in an agent turn on Node) |
| 4 | pictures | the picture engine behind the agent's picture tools (painter.rs, painter_run.rs: sd-server or sd-cli) | cut-over, not wired: sd-cli's and sd-server's command lines, the sd-server request body, the memory-saving flags for each card size (paintFlags), the output name and the made-file check are byte-identical to Node's in 39 cases (tests/painter_args.rs); sd-cli run once and sd-server started and waited for until its model is ready (painter_run.rs, fakes in unit tests); left: the routes that use them, sd-server's idle unload, graphics-card headroom, restarts, a leftover sd-server after a crash, the img_gen and vid_gen calls and their progress, ComfyUI, Now running's picture line |
| 4 | pictures: writes | POST /api/more-pictures | not started (settings write and a download) |
| 4 | mesh | GET and POST /api/share-brains, GET /share-brains/link-log, /bob-net/carry-out, /bob-net/pair, /lend/powers (mesh.rs; Mesh, Bob's Bob-Net) | ported, parity on the mesh home (25 calls: the view with passcodes set, short and on a device whose address isn't usable, the link log's two halves and line counts, every switch, a device added, added again with no passcode, refused for a short passcode and a bad address, reordered and removed, the task pick kept and dropped, More Bobs and the speed cap back to Auto, every refusal, the logbook lines); cut-over: each device's last hello, the introductions, pairings under way and a lent card are Node's memory, so Rust answers as a Node that just started (ok null, none, none, none); the POST does not send Node's follow-up hellos (`check`, Split large models switched on) or introductions, and has no lent card to close. A new passcode is locked with the box before it is written, and a box that won't open refuses the write (Node would write the passcodes it couldn't open as empty). Still Node's: GET /share-brains/links, /share-brains/wifi, /bob-net/party, /net-overlay, /bob-net/cube, /bob-net/cards, /bob-net/tailnet, /bob-net/glance, /bob-net/find, /lend/hello (each asks the other devices, the network or the Wi-Fi card) |
| 4 | bob-net: writes | POST /bob-net/cards, /bob-net/introduce, /bob-net/carry, /bob-net/carry-out | not started (cut-over: other computers, never contacted in tests) |
| 4 | bob-net: files | GET /api/net-files, /api/bob-net/files/get, /bob-net/files/hash; POST /api/net-files/{send,pick,answer,stop,resume,forget}, /api/bob-net/files/{offer,offer-folder,said,stop} (mesh_files.rs) | ported, cut-over: 13 tests with two made-up devices, and by hand both ways against Bob 4ac3ae6. Answers match Bob's fields; GET /api/net-files adds `door`, and `?models=0` leaves `brains` out |
| 4 | bob-net: pairing | /api/pair/hello, /pair/ask, /pair/status, /pair/finish (through the door only); GET /api/bob-net/find, /bob-net/tailnet; GET and POST /bob-net/pair; POST /bob-net/answer (mesh_pair/) | ported, tested with fakes (mesh_pair/tests.rs: Node's own X25519, HKDF, number and AES-GCM vectors, a whole sealed pairing between two fake computers swapping passcodes and one link key, No, Yes with the door shut, every refusal and the rate limit, home asks sealed only, old cards expiring, the found list grouped, the home scan list); bob-core's door lets /api/pair/* through before the passcode, from Tailscale or this home network only (crates/core/src/door.rs `pairing`). Not checked between two real computers yet |
| 4 | bob-net: lending a brain | GET /api/lend/hello, POST /api/lend/chat; Borrow a brain in a chat reply (mesh_lend.rs; agent/live.rs `Borrow`, `borrowed`) | ported, tested (mesh_lend.rs: the lent ask cleaned, refusals, abilities; live.rs: a reply thought on another device, one that drops out mid-answer taken back, a busy one passing to the next). Not checked between two real computers yet |
| 4 | bob-net: sharing a card | POST /api/lend/card, GET /api/lend/powers (mesh_card.rs, mesh_gate.rs, card_use.rs, mesh_log.rs, engine/card_server.rs); models split across devices' cards at load (engine/server.rs) | ported, tested with fakes (the ask cleaned, refusals, the gate's one device, room kept free, the card taken back, sealing keys, engine_life.rs loads across a card and again without it). Never run on two real cards yet |
| 4 | bob-net: whole jobs | POST /api/guest/jobs, GET and POST /api/guest/jobs/*, POST /api/net-chat/answer (mesh_jobs.rs, agent/live/away.rs; share-jobs.js, job-pick.js) | ported, tested between two brains in one test (tests/mesh_jobs.rs: the reply, cards, files, Stop, a dropped line, a device that goes quiet). Not checked between two real computers yet |
| 4 | bob-net: links | GET /api/share-brains/links (mesh_check.rs), GET and POST /api/share-brains/wifi (wifi_tune.rs; wifi-tune.js) | ported, tested with a fake Windows computer. Calibrate never run on a real Wi-Fi card yet |
| 4 | everyday | GET /api/everyday/today, /api/everyday/profiles, /api/everyday/spending, /api/checkins, /api/weekly (everyday.rs) | ported, parity on 3 everyday homes (check-ins daily, on weekdays and every few hours with their own lines, last results of every shape; reminders and schedules of each kind, a reminders file that isn't a list, a schedules file that isn't JSON and a schedule with no time; weekly stats with a byte-order mark; the people with none set up; no spending sheet yet) and the fresh home, and the spending sheet on 3 locked-box homes (a sealed sheet that opens, one the box can't open, one saved plain by an older Bob with totals as text, missing and null); can switch on now (Node reads these files on each call; its weekly stats are the file it writes after each reply). The today card's weather asks open-meteo.com through `Outside` (unit-tested with a fake; parity homes name no place) |
| 4 | everyday-live | GET /api/everyday/focus (everyday.rs) | ported, parity on the same 4 homes; cut-over: a running focus timer is Node's memory (Rust gives none running) |
| 4 | everyday: more | POST /api/everyday/{focus,spending,profiles,seen}, /api/checkins, /api/users/switch, /api/digest/now | not started. GET /api/everyday/spending and spending.csv are ported (everyday group; parity on 2 raw homes and 3 locked-box homes); routines are their own group (below) |
| 5 | routines | GET /api/routines (brief, one routine, one run, everything); POST /api/routines create, save, bringIn of a saved routine, remove, approve, on, rollback, stop (routines.rs) | cut-over (Node keeps its runs in memory and looks at what starts each routine every minute; a GET deletes run records past the newest 50): 26 calls on the routines home compared with Node by answer and files (routines on, off, changed since their OK, paused, with 25 problems, reading e-mail under the mail lock, unreadable, misnamed; versions, runs, rollback, remove); New routine and bringing a saved one in (random ids), the 403s from another computer and the run records in tests/routines.rs. An n8n workflow is turned into a routine (n8n_import.rs): 107 made-up workflows compared with Bob's importN8n in tests/n8n_import.rs |
| 5 | routines-run | GET and POST /api/routines with Run now, Test and Stop, plus the once-a-minute look, carrying on a cut-off run and pausing after two failed runs (routine_run.rs), and the routine tools calculate, compare_files, query_data and make_chart (agent/run_tools.rs) | cut-over, off by default: its background work starts only when bob-core runs the group. 14 tests in tests/routine_runs.rs against fakes and a fake model server; see Running routines below |
| 4 | games | GET /api/games, /api/adventure, /api/adventure/players (games.rs) | ported, parity on 7 games homes (a kept game of each of hangman, Hidden fleet, Trivia night with two players, Mini crossword, Code breaker, Riddles picked up again; scores, Bob's new words of every shape, daily streaks, kept stories; saved campaigns, characters, beasts met, the clan roll; Gaming on, nothing equipped, keeping off) and the fresh home; cut-over: the game being played, Adventure's live game and the Bobs on Bob-Net are Node's memory (Rust gives the game kept on file or none, and no game at the table) |
| 4 | games: files | GET /api/adventure/storybook/<id>, .../<id>/save, /api/adventure/export/<id> (storybook.rs) | ported, parity on 2 raw homes (a campaign with scenes before, between and after the log, pictures from the painter put inside, a missing one, every kind of log line, the party from you, a friend and Bob-Net, quests done and not; one with nothing; a file with a byte-order mark; ids missing and malformed; scenes saved as an object, 409 as in Node); cut-over: Node shows the game at the table from its memory, Rust the saved one |
| 4 | games: more | GET /api/adventure/journey, /api/games/story; POST /api/games/*, /api/adventure/* | not started: the journey is checked against its land, made by journey-world.js (not ported); the story is a page of its own; the POSTs play the games with a brain |
| 4 | rooms-live, bots | GET and POST /api/telegram, /api/discord, /api/rooms/discord (bots/) | ported 22 Dec 2026: the bots run in the Rust brain; tests use a fake Telegram and Discord. See docs/handoffs/telegram-discord-accounts.md. The row below is the earlier read-only port |
| 4 | rooms-live | GET /api/telegram, /api/coding-agents (rooms.rs) | ported, parity on 4 rooms homes (Bob on Telegram off, on and paired with no token, settings of the wrong shapes; coding agents of every kind and state with repeated names, more than twelve, kinds Node takes from Object's own names, ids as numbers, a custom program; Claude Code's hooks in every event, in three, and in shapes that make Node's check throw; files missing, null, not JSON or with a byte-order mark) and the fresh home; cut-over: Node's Telegram bridge (its poll loop, bot name and pairing code) and its coding agents (their runs, the Claude Code sessions outside Bob) are memory made at start, so Rust answers as Node does right after start with nothing running, and answers 501 while Bob on Telegram is on and waiting to be paired (Node's random code) and while it is on with a token (talking to Telegram). A token sealed in the locked box is opened with it (parity on 3 locked-box homes) |
| 4 | rooms | GET /api/email-account (rooms.rs) | ported, parity on 3 locked-box homes (a saved app password that opens and one that doesn't, known and unknown mail servers, a sending server of its own, odd ports and folder names), the fresh home and a rooms home; can switch on now (Node reads settings and the locked store on each call) |
| 4 | rooms: more | GET and POST /api/claude-door (POST /api/email-account is ported, group rooms; coding agents, group shell) | not started: Hands for Claude counts the tools Bob offers, from Node's tool table made at start, and reads the Claude apps' own settings; the POSTs write config.json, the locked box and Claude Code's settings |
| 4 | refs | GET /api/refs, POST /api/refs (a picture onto the shelf: chat attachments), GET /refs/<file> (refs.rs) | GET ported, parity on 3 homes (PNG, JPEG upright, on its side and upside down with the EXIF note little- and big-endian, WebP of all three kinds, words, a cut-off file, a missing file, sizes kept in refs.json, a name with a leading slash, an empty name; a null entry and a name that isn't text, both 500 as in Node); can switch on now (Node reads the shelf on each call) |
| 4 | memory | GET /api/memory/text (memory.rs) | ported, parity on 2 memory homes (a file with a byte-order mark, Windows line ends, a byte that isn't UTF-8 and a zero byte; a scrambled file, 401 as Node answers while locked) and the fresh home (no file); cut-over: Node opens a scrambled file once the passcode was typed (the key is its memory), Rust never does |
| 4 | memory: more | GET /api/memory/sources, POST /api/memory/{text,forget,recall}, /api/digest/now (group memory-writes); GET /api/fade, GET+POST /api/amnesia (chat-writes); POST /api/refs, /api/refs/{upright,update,delete} (kit-writes) | cut-over (chat_memory/): parity on the chat-memory home (52 calls, answers and files compared with Node); recall and the digest unit-tested. Differences: [docs/handoffs/chat-memory-routes.md](../../docs/handoffs/chat-memory-routes.md) |
| 4 | safety | GET /api/lock/state, /api/lock, /api/quarantine, /api/no-internet (safety.rs) | ported, parity on 2 safety homes (a lock switched off with a passcode, the idle time past a day and encryption ticked; quarantine on with someone in it and more history than shown, a retired reviewer name on the clan roll; allowed sites of every shape; nothing set, a quarantine file of the wrong shapes and a reviewer with no name) and the fresh home; can switch on now (Node reads these files and settings on each call) |
| 4 | safety-live | GET /api/private-web, /api/trace-log (safety.rs) | ported, parity on the same 3 homes (log files rolled, live, kept and others beside them); cut-over: Private web's desktop and browser are the desktop window's (Electron), the monitoring log's recent turns are Node's memory (Rust gives what Node gives with no window and nothing logged yet) |
| 4 | safety-writes | POST /api/quarantine/settings, /quarantine/release, /api/quarantine/*, POST /api/lock, /lock/now, GET+POST /api/secrets, POST /api/private-web (safety_routes.rs) | ported as a cut-over group (answers once Node stops): the routes follow Node's handlers; the passcode door and its cookie are slice 17. Not ported: /lock/reset, /lock/spare/*, /api/spares (spare keys), /api/phone-access, /phone-access/firewall, /api/apps-door, /api/no-internet, POST /api/trace-log, /api/net-log, the secrets box switched on or made fresh (POST /api/secrets `on`, `freshBox` answer that). GET /api/trace-log/text is ported (group safety, parity on 2 raw homes). Handoff docs/handoffs/rust-safety.md |
| 4 | helpers | GET /api/howtos, /api/own-kit, /api/adventure/journey/trophies (helpers.rs) | ported, parity on 2 kit homes (how-tos live, on the shelf and past their 30 days, made tools live and shelved, trophies cleaned and kept; a null how-to and a trophies file that isn't a list); can switch on now (Node reads these files on each call) |
| 4 | prompts | GET /api/prompts, /api/honesty (helpers.rs) | ported, parity on 2 homes (saved prompts cleaned, named from their words, ids kept, repeated or made; honesty scores before and after ten answers, corrections over the answers, kinds of every shape; nothing saved); cut-over: canPick is whether Bob's own window has the file picker (Electron, Node's memory), and Node reads honesty.json once and keeps it in memory |
| 4 | helpers: more | POST /api/howtos; /api/more-tools, /api/search-backup, /api/harness*, /api/crash*, /api/health, /api/quiet, /api/settings-undo, /api/guest, /api/gpu, /api/downloads | not started (GET /api/more-tools needs the locked store; /api/quiet and /api/harness need the computer's own time zone) |
| 4 | files | POST /api/file/info, GET /api/file/peek, /api/made, /api/home (files.rs) | ported, parity on 2 files homes (mentions of every shape: inside the inn, a painter picture by its /images/ link, a secret, the settings file, a folder, a missing file, quoted, outside every allowed folder, a number; the start of text files of every length and a binary one; Made by Bob with repeats, a missing file, a file outside, a folder, a date that is text, no date, its kind, words and limit filters, and a painter picture not on the list; the home's sizes; a list entry with no path, 500 as in Node) and the fresh home; can switch on now (Node reads these files on each call) |
| 4 | files: raw | GET /api/file, /images/*, /api/thumb, /api/song (files.rs, wave.rs) | ported, parity on 2 raw homes (pages, text, plain bytes, models and unknown kinds with their types and the sandbox header; folders, missing files, secrets and the settings file refused; pictures by name, with a space, a bad escape, a name with a path; songs in 16-, 24-, 8- and float WAV, extensible, streamed, silent, short, broken, an MP3, bars asked as 4, 500, text and 33.5, a song's details of every shape, a Made list Node can't read; thumbnails for a picture, a clip with no FFmpeg, a file that has none); can switch on now (Node reads the files on each call; the thumbnail cache is written as Node writes it) |
| 4 | chats: save | GET /api/chats/save (chat_export.rs) | ported, parity on the same 2 homes (Markdown, JSON and PDF; a chat with older messages, pictures, tool steps, forgotten and kept words; a title with letters NFKD turns into others; an empty chat; a bad id, none, the switch off); can switch on now |
| 4 | files: more | POST /api/jobs/undo, /api/home (move) | not started: moving the home is Bob's own window (Electron); the rest write. File views, opening, the clipboard, Save as, diagram saving and the help bundle are ported (group "shell", below) |
| 4 | app | GET /api/update/status (app.rs) | ported, parity on 2 files homes (an update stuck starting with the launch log's last line; one with no start time and an error already written) and the fresh home (none); can switch on now (Node reads update-status.json on each call) |
| 4 | app-live | POST /api/activity (app.rs) | ported, parity on the same 3 homes; cut-over: the time of the last activity is Node's memory (brain.lastActivity); Rust answers as Node does; bob-core's `Brain::activity` touches the chat desk's idle clock for it, as for any POST |
| 4 | app: backup | GET /api/backup (app.rs) | ported, parity on 3 locked-box homes (keys by every kind of name, opened, unopenable, plain, with a line break, empty; the phone passcode sealed and too short; apps' environments as objects and lists, with ids that aren't text; backup settings and state of odd shapes), the fresh home and a rooms home; in the app group. Inside Bob's own window (BOB_APP_DIR set) it answers 501: Node can then start Bob again for a restore (canRestart), which Rust can't tell |
| 4 | app: more | POST /api/backup*, /api/update/cancel, /api/stop-after, /api/gaming-lock, /api/pick-folder, /api/self-work/copy | not started: the backup POSTs write zips and restores; the folder picker is Bob's own window (Electron); the rest write or stop Bob. The window, update, uninstall, quit and wake routes are ported (group "shell", below) |
| 4 | shell | POST /api/window-front, /window-bar, /watchdog/restart, /quit, /wake, /open, /open-at, /clipboard, /save-as, /diagram/save, /update/start, /update/restart; GET /api/file/doc, /file/pdf, /update/check; GET and POST /api/help-bundle, /api/uninstall; POST /api/coding-agents, /api/coding-agents/* (crates/brain/src/shell/) | ported with unit tests (fakes for the window, the system's open, GitHub and the coding agents' programs); no parity recording (Bob's window is Electron). The window is reached by tagged lines on bob-core's stdout (shell/window.rs): the switch-over must call `shell::window::attach_stdio()` and read them. Update finds newer releases but never installs (canRun false until the owner approves an updater). See docs/handoffs/app-shell-routes.md |
| 5 | kit-writes | POST /api/prompts, /api/refs, /api/refs/{upright,update,delete}, /api/own-kit/{delete,restore,purge} (chat_memory/kit.rs) | cut-over: parity on the chat-memory home |
| 5 | memory-writes | POST /api/memory/{text,forget,recall}, GET /api/memory/sources, POST /api/digest/now (chat_memory/memory.rs) | cut-over: parity on the chat-memory home; recall and digest unit-tested |
| 5 | chat-writes: more | POST /api/chat/try, /api/chat/save-test, /api/chats/share, /api/chats/look, /api/chats/bring-in; GET /api/fade, GET+POST /api/amnesia (chat_memory/chats.rs) | cut-over: parity on the chat-memory home; try, save-test, look and bring-in unit-tested (new ids and times) |
| 5 | chat-writes | POST /api/chat/msg-edit, /api/chat/msg-delete, /api/chat/redo, /api/chat/clear, /api/pins, /api/pin, /api/topics/{rename,edit,pin,fade,merge,move,accept}; fading in delete mode (the desk's minute timer) | cut-over: 47 calls on the chat-writes home, each write compared with Node by its answer and the files it changed (tests/parity.rs); the sweep unit-tested |
| 5 | chat-writes: delete | POST /api/chats/delete { ids } | Lightsmith's own, not in Bob: picked chats go to the Recycle Bin (this computer only; a chat with a job stays); unit-tested in chat_writes.rs |
| 5 | settings-writes | POST /api/settings, /api/settings-undo | cut-over: 109 calls on the settings-writes home and 10 on settings-undo, each answer and the files it changed compared with Node (below) |
| 5 | model-writes | POST /api/models/{role,use,cancel,pause,resume,move,remove,clear,download,scan}, /api/catalog/latest, /api/presets, /api/presets/pick | cut-over: 53 calls on the model-writes home, each answer and the files it changed compared with Node; real downloads in tests/downloads.rs against a fake server on this computer; engine installs and updates (engine:<id>, @newest, @missing) in tests/engine_installs.rs against a fake GitHub on this computer, Bob's own installers and the set-ups after a download in tests/engine_setups.rs (below) |
| 5 | engine-keeper | no routes of its own: the engine keeper's thread, its view in GET /api/settings and the check when POST /api/settings switches it on (engine_keeper.rs) | cut-over, off by default (a background group: bob-core accepts it in --rust, Brain::start_groups starts it). 6 tests in tests/engine_keeper.rs with a fake outside; see The engine keeper below |
| 5 | engine-writes | POST /api/engines/back, /api/engines/remove (engine_install.rs) | cut-over (Node's engine holds the files of the build it runs, and Node's engine paths are worked out at start): 17 calls on the engines home compared with Node by answer and files (Go back over a kept build, twice, with engine-blocked.json written and cleared; Remove of a whole engine, its .previous and .incomplete copies; engines that share a folder, have no kept build, aren't here or don't exist) |
| 5 | tidy | POST /api/topics/forget (chat-writes) and GET /api/topics/forget-preview (chats); GET /api/hk, POST /api/hk/scan, /api/hk/tidy, /api/hk/run; POST /api/chat/compact (agent) | cut-over: 23 calls on the forget and tidy homes compared with Node by answer and files, the logbook's lines included (tests/parity.rs); "Tidy up now" and "Sum up and carry on" replayed against Node's recordings with the fake model server (tests/live.rs: requests, queue and housekeeping events, the files they leave); recycle.rs, the logbook and Tasks tidies, the rounds in Tasks and the idle round every five minutes unit-tested |
| 6 | write inventory | every other POST outside Lab, hands, voice, pictures and Bob-Net (listed by area under "Write routes still Node's") | not started |

## Writes (cut-over groups)

A write is ported with parity on its answer and on the files it leaves: tests/parity.rs takes every file of the home
copy before and after each call that isn't a GET, on Node's copy and on Rust's, and compares what was made, changed or
deleted (`files` in the recordings). The temp folder reads <HOME>; a time the call stamped (milliseconds, an ISO time
or a saved chat's "2026-11-11 09:30" or a logbook line's "2026-11-11, 09:30", a file name's stamp to the second
"2026-11-11-09-30-15", or a bare day "2026-11-11", within a day of the call) reads <NOW>, in
answers too; a new message id (eight random hex digits not in the home already) reads <NEWID>. `ignoreFiles` in
cases.json lists the files left out, each with its reason (none today). The logbook (inn/logbook.md) is compared by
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

After a save the housekeeper fills the document index and starts or stops the watch over the document folders
(docMeaning, docFresh, notesFolders). What only a running part of Node does and is not done here, and needs nothing on
disk: the engine's memory modes (brainMode, ollamaKeepAlive, quickOnCpu), the idle check (autoSession), the queue's pump
(chatWhileBusy), the second download slot (downloads), the battery look and the one-minute test on a new card
(laptopMode, newCardTest: card-seen.json is written as cardCheck writes it), the engine keeper's check
(engineUpdates turned on: Settings, Engines asks GET /api/engines/latest). Turned off, the document switches delete
the meaning index (doc-index.json), the tool record goes (tool-record.jsonl), and toolLearningForget deletes
tool-learning.json. Turning catalogUpdates on fetches the newest brain list through `Outside` as POST
/api/catalog/latest does (the parity homes never turn it on, as Node would ask GitHub; unit-tested with a fake);
a list that isn't JSON says so in Lightsmith's words, not V8's.

sandboxCode (Code sandbox) saves on and off as it comes, with no sandboxWhy: a deliberate difference. Node's sandbox
is its own permission model (selftools.js sandboxHolds runs a probe tool under node --permission) and offers
run_in_sandbox; Lightsmith's is the run_code tool (agent/run_code.rs, the Models project's lesson contract), and a
language that can't run on the computer says why when it is called.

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
- A brain that needs a Hugging Face account (hf-sign-in.js): the saved HF_TOKEN (the environment's first, else the
  locked secrets) goes in the Authorization header to https://huggingface.co only, redirects followed by hand (at most
  8, each hop checked), and a 401 or 403 with the key sent says to accept the model's terms. ACE-Step's checkpoints go
  into its own folder at their repo paths (ModelShop.dest), and its half-finished cache is tidied after. A brain that
  comes only through Ollama while Ollama isn't the engine goes on the list and fails there with Node's words.
  Nothing on the download route answers 501 any more: a refusal is a 409 with its reason, and an entry with "notYet"
  is refused with that reason before anything goes on the list.
- Models already on the drives (model_find.rs, Bob's model-find.js of Dec 14, newer than the recorded answers): POST
  /api/models/find-on-drives, and once by itself after the first start ("findModelsAtStart": false in config.json
  turns that off). At start the shop also carries on with waiting downloads (Node leaves them waiting), rescans the
  model folders and checks for a newer model list once a day.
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

With Lock my chats and memory on, the sealed files are read and saved sealed once the passcode is typed; before that
"Tidy up now" and "Sum up and carry on" answer 401 and change nothing. Expiring memories, the weekly digest, Relevant
memories only, Memory sources and the document index run in Node's order. With the embedding model on this computer a
group joins the topic whose vector is nearest (above 0.86) when no id or name matches; without it, names only.
"Sum up and carry on" in a guest chat keeps the summary in memory and saves no facts.

The idle round (housekeeping.js tick on its five-minute timer, hk_brain.rs `tick`): started with the desk (the agent
group), it does nothing unless housekeeping is on and Bob is idle: no job running or waiting and ten quiet minutes
since the last activity (the desk's `touch`: a chat message, a turn's end, a session switch, and any POST but
/api/quit, which bob-core passes on through `Brain::activity`, as server.js sets brain.lastActivity). It asks the
housekeeping brain only while that brain is the one loaded (or Wake the brain for it is on), stops at the next chat
once the user is back (the round in Tasks says so), scans at most every six hours (SCAN_EVERY), does the automatic
tidies ("tidied by itself: ..."), says what waits ("tidy") at most once a day (ASK_EVERY) and notes lastRun. With
a person's profile in use (profileNow), or the chats locked, the timer's round waits. Unit-tested with the desk's clock (the_idle_round_waits_for_quiet). GET /api/idle counts quiet
time as server.js's quietFor does: from brain.lastActivity (`Brain::last_activity`: set when the brain starts and
on every POST but /api/quit), or from the desk's own last activity (a turn's end, the queue) when that is later.
While Node runs, each side counts its own requests, so the two answers differ by when each last heard from the user.

**The logbook** (logbook.rs, brain.js log): one line per thing Bob did, "- <en-CA short date and time in Bob's time
zone> | kind | words", squashed to one line and cut at 200 characters, " | turn <tag>" inside a chat turn, the header
first when the file is missing; writing it never fails a route. The time zone is read from the system's zone files
(zone.rs: TZif and its closing POSIX rule) only by the app; tests and Windows use UTC for any other zone (masked to
<NOW> in parity either way; unproven in our lab, as we have yet to test other zones on Windows). Written as Node writes
them by every ported write: Settings ("changed: <keys>", the engine named, "saving what Bob makes in", "Qwen word
settings", "session | now <id>"), Put it back, the presets and a chat's preset, Bob's models and roles, editing,
deleting, Try again and clearing chats, merging topics, forgetting a topic, tidying (each item, or why it couldn't),
the housekeeping brain's summaries and filing, the Set it up cards, a job waiting for a download. A guest
chat's words are kept out of it (`hush`, the newest 20, in memory only). Not written yet: the agent turn's own lines (tools,
errors, why a turn stopped, the engine's lines), which tests/live.rs does not compare.

Not ported, so not in ROUTES (Node keeps answering them while it runs): /api/chat/try, /api/chat/save-test,
/api/chats/share, look and bring-in.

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
interrupted). Engines go on the list as Node puts them there. The
folder card (offerFolder) is never shown by the Rust agent.

### Write routes still Node's (inventory)

Every POST, PUT and DELETE route in server.js and the route modules it loads (Bob 4ac3ae6), found by searching them
for a write method beside a path, less what the cut-over groups above answer. Lab, hands, voice, pictures and Bob-Net
are left to their own port (/api/lab/*, /api/hands/*, /api/speak, /api/talk*, /api/transcribe, /api/voice/*,
/api/more-pictures, /api/bob-net/*, /api/net-chat/answer, /api/lend/*, /api/net-files*, /api/share-brains*,
/api/guest/jobs). A route here that also answers GET keeps its GET where a read group has it.

| Area | Routes | What it would take |
|---|---|---|
| Chats | /api/chat/try, /api/chat/save-test, /api/chats/share, /api/chats/look, /api/chats/bring-in, /api/fade, /api/amnesia | share links, importing other apps' chats, the fade switch's sweep settings |
| Jobs and the agent | /api/stop-after, /api/jobs/undo, /api/prompts, /api/checkins with runNow (the settings are ported, slice 10) | the desk's Stop after, undoing a finished job's files, the / menu's saved prompts, check-ins |
| Memory and documents | /api/memory/forget, /api/memory/recall, /api/memory/text, /api/digest/now, /api/howtos/answer, /api/howtos/edit, /api/howtos/delete, /api/own-kit/delete, /api/own-kit/restore, /api/own-kit/purge, /api/refs, /api/refs/update, /api/refs/delete, /api/refs/upright | memory files and their vectors, the weekly digest, how-tos and Bob's own kit (with their shelf), attached files |
| Harness switches | none: ported in group "harness" (harness_routes.rs, slice 10) | |
| Settings and this computer | /api/lock, /api/lock/now, /api/lock/reset, /api/spares, /api/secrets, /api/users/switch to another person (501), /api/self-work/copy, /api/more-tools, /api/search-backup, /api/private-web, /api/trace-log, /api/quarantine/release, /api/quarantine/settings, /api/email-account, /api/telegram, /api/discord, /api/gaming-lock, /api/pick-folder, /api/home, /api/phone-access, /api/phone-access/firewall, /api/apps-door, /api/pair/*, /login, /unlock | the passcode lock and the vault key, people's profiles, the locked secrets store, backups (zip, restore, restart), git for repositories, the privacy cards for outside services, Telegram and Discord, folder and file pickers and the system's open, the firewall rule for phones, pairing |
| Brains and engines | /api/models/download of an engine set up by its own installer or after its download, /api/speed-test, /api/brain-place/*, /api/guppi-cal/*, /api/rent/* (catalog-find, catalog-added and own-models are ported in group "model-writes": catalog_pages.rs, own_models.rs) | those engines' installers, Hugging Face search, brain files picked by hand, the running engine (speed test, calibration), rented machines (rental.js) |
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
  `node crates/brain/tools/bob-tables.mjs <bob>/app`. Run it again whenever Bob changes them, then record again.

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
- The engine table is generated from Bob's engines.js for each computer: `node crates/brain/tools/engine-tables.mjs <bob>/app`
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

POST /api/models/move and /remove change the download list (moveDownload, removeDownload), not model files.

## Routines (routines.rs)

GET and POST /api/routines as hands-routines.js routinesRoute answers them, with src/routines.js's store
(inn/bob/routines: <id>.json, state.json, versions/<id>/<n>.json, runs/<id>/<start>-<id>.json) and
public/routine-nodes.js's cleanRoutine, checkRoutine, graphHash (FNV-1a over the graph's JSON, in UTF-16 units),
approvalLines and triggerWords. The node kinds, the routine tools, the pin types, what each field accepts, the limits,
the tools a routine that reads e-mail may still use (mail-guard.js AFTER_MAIL) and the Hand's label are generated
from Bob's files: `node crates/brain/tools/routine-tables.mjs <bob>/app` writes `data/routine-tables.json`. Each answer is
the whole view ({ on, label, list, nodes, tools, groups, pins, accepts, afterMail, outFolder }) with the change on top;
an error is 400 with Node's words; the logbook gets Node's lines ("new routine ... (your click)", "switched on with
your OK: ...", "went back to version ...").

Node's ways kept:

- A node kind, tool or pin named after something every JavaScript object has (constructor, toString, valueOf,
  __proto__, ...) counts as found, as Bob's plain-object lookups find it: a node of kind "constructor" is no problem, a
  tool "toString" is "The tool \"undefined\" isn't on this replicant matrix right now.", and a routine whose OK lines
  or checks reach for such an entry's fields fails the whole answer (500 for GET, 400 for POST) as Node's TypeError
  does.
- A routine is read from <id>.json but takes the id written inside it; the file names that count are
  [A-Za-z0-9_-]{1,40}.json, state.json aside. approvedAt is left out when the OK has no time. Remove logs
  "routine removed (your click)" whether or not there was one. A GET of a routine deletes its run records past the
  newest 50, and a run record with no steps makes the list fail (500), as in Node.
- Rollback rounds the version (1.4 is version 1) and keeps the routine's OK only when it goes back to exactly what was
  OK'd; Remove leaves its versions and runs in place.
- `here` is true for every routine tool: each one is in Node's tool table in every home (a switch only hides a tool
  from the brain), so a tool "isn't on this replicant matrix" only for a name outside ROUTINE_TOOLS.

Differences, cut-over and not ported:

- With only the "routines" group on, nothing runs in Rust: Run now and Test answer 501, Stop answers stopped: false, a
  routine's `running` is "", and a run is always read from its file; Node keeps running routines. The
  "routines-run" group (below) runs them.
- Bringing in an n8n workflow (public/n8n-import.js is n8n_import.rs) saves it switched off and needing an OK, and
  answers with the import's report; its texts are in Lightsmith's words. A routine saved from Bob, a file that is too
  big and one that isn't JSON are answered as Node answers them. What differs from Bob on purpose is in
  docs/handoffs/routines-n8n.md.
- Routine files are read in name order (Node takes the folder's order), so two routines with the same name may list
  in another order; names are compared with settings.rs locale_cmp, close to localeCompare for plain names. Nodes
  with the same id are fingerprinted in the order they came (Node's sort gives no order for them).
- outFolder is routinesOut from config.json when it is a path (as in tests), else Documents/Bob/Routines in the
  user's home folder. Unproven in our lab, as we have yet to test, on Windows and Mac.

## Running routines (routine_run.rs, loops.rs)

Group "routines-run" answers GET and POST /api/routines in place of the "routines" group (its rows come first in
ROUTES; the store, the checks and every other POST are routines.rs's) and adds what routines.js RoutineRunner does:
runRoutine's walk of the graph (every box kind, the failed pin, For each with its `#i/` step keys, the 400-step cap,
a Stop box, Test's "would ..." lines), one run of a routine at a time with up to 20 waiting, Stop, the record after a
run (lastRun, fails, pausing after 2 failed runs in a row with a tap on the shoulder), carrying on runs Bob was closed
in the middle of, and the minute look (`routine_run::start`: first after 5 s, then every 60 s). Run now and Test log
"run now: <id> (your click)" and "test run: <id> (your click)" and answer the whole view with the run once it is
going, as Node does after its 150 ms wait.

The steps (hands-routines.js runDeps): a tool box runs through Bob's tool runner (agent/run_tools.rs) with the routine
card's OK in the logbook, its limit of 5 minutes and Node's retry wait; files go in the routine's own folder; taps
broadcast a reminder event (to the phone too when phoneReminders is on); posts go to the Routines chat. "Ask the
brain" asks the small brain (sessionBrains.small, else the gaming brain) on a second engine beside the main one
(Engine::beside: besidePort or the port after Bob's, half the cores, CPU only, its own pid, args and load files),
started when needed and stopped after unless the brain mode is "always" or the session runs light; `--agent-engine`
points it at a running model server instead. The request is the agent's body with no tools and thinking off, sent
with a connect timeout and streaming, and /health is asked before the server is called lost.

The background work lives in loops.rs: a quit flag that wakes every sleeper at once, and the threads, which
`Brain::stop` joins. `Brain::start_groups` (called by bob-core with its `--rust` groups) starts nothing unless its
group is named.

Node's ways kept:

- A Routines-chat post has no question ahead of it, so saving the chat moves it straight to routines.older.json
  (without its `routine` mark), and routines.json stays empty, as in Node's saveSession.
- When a run carries on, a For each box runs again (its list is read anew); only its inner steps already done are
  skipped. A change that had begun is not run again (the run fails at it with Node's words); a step that only looks
  is run again.
- A new file named exactly like something every JavaScript object has (toString, constructor, ...) never starts a
  folder routine: Node's `name in seen` finds it. toString.txt does start it.
- The time trigger's `at` is en-US toLocaleString in the computer's time zone, with the narrow no-break space (U+202F)
  before AM or PM that current Node writes.
- A tool step's own limit ends the step, but the tool goes on in the background, as Node's promise does.

Differences and not ported:

- Node changes a routine's state on its one thread; here the minute look and runs ending on other threads change
  state.json at once. Store::set_state reads, changes and writes it as one step (the brain's changes take turns), and
  saving.rs gives each save a temp file of its own (the process id and a count): with one temp name per process, two
  saves at once mixed their bytes, a reader found half a file, and a routine read without its OK refused to start
  (the minute look test once waited in vain under a heavy load). saving.rs tests saves from several threads at once.
- Node's 170-second abort on the small brain's answer and its 3-minute limit on a brain step are left out (the port
  puts no whole-request limit on a brain call); Stop and the brain stopping end the wait.
- When the brain stops (Bob closing), a run going is left "running" on disk, so it carries on at the next start, as
  when Node's process ends; Stop, switching a routine off and Remove end it as "stopped".
- A folder's files are looked at in name order (Node takes the folder's order), so several new files start their
  runs in name order.
- Every tool a routine step can name runs (see "Routine tools" below), and gets the step's fields under the names the
  tool reads (routine_run.rs `tool_args`; in Bob, calculate, compare_files, search_files, query_data, make_chart,
  file_hands and convert_file steps lose fields the tool calls something else).
- New email and web page changes start routines (`fired`; mail through agent/mail_read.rs, pages through
  page_watch.rs). With Ollama as the engine the small brain's step is asked through Ollama (`ask_ollama`). besidePlace (putting the small brain on the graphics card) is not ported: the
  second engine always runs on the CPU. Unproven in our lab, as we have yet to test, with a real Lamplight build.

### Routine tools (agent/run_tools.rs, calc.rs, compare.rs, data.rs)

The routine tool table (public/routine-nodes.js ROUTINE_TOOLS) beyond the first six, in the order a routine most likely
uses them. Each is ported from Bob's tool code into the agent's tool runner (run_tools::run), which the routine runner
calls, so the agent has the same tool. Off by default as in Bob: each needs its More tools switch, Web search or its
Hand, and the "routines-run" group.

The chat agent offers every tool group as Bob builds it (agent/tools.rs, agent/toolbox.json from
tests/prompts/gen-toolbox.mjs): offTools for any settings, groupsFor with the Hands' groups and the shared Undo,
guessGroups, toolboxPrompt, use_tools (its words, its chip, and handOffWhy for a Hand that is off), frontDeskTools
(ask_together with any tool that has a check of its own, show_plan with Plan before big jobs) and every schema,
including the ones Bob words from the settings (projects, the gap fixes, quick notes, Python in the sandbox, saved web
services, the memory switches) and the per-system words of the Apps and Security Hands. Checked against Node on 22 sets
of settings (tests/golden/toolbox.json). The More tools switches no longer stop a chat (check_settings), except
forgetMemory, realXlsx and honestNothing, which change more than the tool list. A tool whose run isn't ported answers
Unsupported by name when called.

Before a tool runs, runToolNow's `usable` check (run_tools::unusable, routine_run.rs run_tool): a More tools switch
that is off answers "Error: <tool> can't be used on this replicant matrix right now."; a Hand's tool whose Hand is off
answers handOffWhy's words, without "Error:"; a web tool with Web search off answers the Set it up card's words
("Not on yet: "Web search" stays off until ...") and logs "offered to switch on web". Neither of the last two is an
error, so the step succeeds with those words, as in Node. Node also keeps the offer in memory (brain.offers) and sends
its card to the routine's own event list, which nobody reads; the port keeps neither.

| Tool | State |
|---|---|
| calculate | ported (calc.js: exact fractions of big whole numbers, bigint.rs; the parser, functions, units, Node's number text); unit-tested against answers from Bob's calc.js. On unless switched off |
| compare_files | ported (compare-files.js: Myers' difference walked as Bob walks it, word changes, readRoots and the secret files); unit-tested against Bob's compareText. Word, Excel, PowerPoint, OpenDocument, EPUB, RTF and PDF files are compared by their words (doc_text.rs; see Document words below), checked through the tool runner against Node's answer for two LibreOffice-made files |
| query_data | ported but SQL: the file checks, the CSV reader, the look at a CSV, readOnlySql; a SELECT, and any SQLite database file, answer Unsupported (Node runs them on node:sqlite; why SQL stays unported is under Tools below) |
| make_chart | ported for a table given in the call and a CSV's first rows (chartSource, rowsFromText, saveDiagram's .mmd file in the painter folder); with SQL or a database file, Unsupported. In a chat its diagram event goes out as Node sends it and is kept with the answer (media) and in the ledger (recorded turn make-chart). Node's quirk kept: asked to "draw" a chart, the answer still gets "Bob didn't make a picture you asked for", as a diagram doesn't count as a picture |
| fetch_page | ported (agent/web.rs; tools.js fetch_page, page-text.js, private-web.js): the link check, the home-network check on every hop, 5 redirects by hand, fetchRetry's one retry, blocked pages named and skipped, mainText, the 2 MB cap, the parts of 15,000 characters, "Try other sources" (a search for the same facts, the Internet Archive's copy) and the sites that blocked Bob in a job, Private web's clean links and headers. Checked against Node on 56 cases with a fake web (tests/golden/web.json, tests/prompts/gen-web.mjs). A PDF or Office link is read whole up to 20 MB and turned into its words (doc_text.rs), checked on 10 more cases in the same golden (a PDF, a scan, a .docx sent as octet-stream, an untyped .pptx, find and part 2 in a document, a broken one, an empty one, one that turned Bob away); Private web's own route fails closed as in Node outside the desktop app |
| web_search | ported (web-search.js searchOnce on the free pages): DuckDuckGo's plain page, then Mojeek's, their manners (the 5 to 10 second gap, robots.txt once a day, the rests after a "slow down" or a robot check, 6 free-page searches for one answer in a chat) and every answer Node gives; checked in the same golden. The backup search services (Marginalia, Brave Search, Mojeek, Tavily, Firecrawl; each off until turned on) are ported too: see Backup search below |
| office_read, file_hands, convert_file, run_recipe | ported (routine_run.rs `hand_step`): the Hand's own check, a logbook line for the approval given on the routine's card, the run, and the files it made |
| read_calendar, read_email | ported (routine_run.rs `run_tool`): the chat's own tools; reading e-mail puts the mail lock on, as in a chat |

Deliberate difference from Bob (security fix): Bob's home-network check (security-web.js isPrivateHost) misses an
IPv4 address carried inside an IPv6 one. A link to `[::ffff:127.0.0.1]` is read by URL as `[::ffff:7f00:1]`, which
isPrivateHost doesn't know (it only knows the dotted form), so Bob opens this computer's own pages through it, on the
first address and on any redirect hop (tests/golden/web.json, case v4-mapped, records Node doing it). Lightsmith
(web.rs is_private_host) checks the IPv4 address inside every IPv4-mapped (`::ffff:a.b.c.d`, `::ffff:7f00:1`, the
long form `0:0:0:0:0:ffff:7f00:1`), IPv4-translated (`::ffff:0:a.b.c.d`) and IPv4-compatible (`::a.b.c.d`, `::7f00:1`)
spelling as the IPv4 address it is, so every loopback and home-network address in them is refused, on every hop.
Unit tests in web.rs (home_network_addresses_inside_ipv6_are_refused, fetch_page_refuses_ipv4_inside_ipv6_on_every_hop)
check the spellings, the first address and redirects one and two hops in; the golden case v4-mapped is checked as this
difference (refused, nothing asked). Public addresses written these ways (`::ffff:8.8.8.8`) are still read. A name
that resolves to a home address is not checked, in Bob or here (as before).

Private web's own route (a proxy or Tor) is ported as Node runs it outside the desktop app: there is no routed fetch
there (no globalThis.bobRoute, and Bob ships no undici for a plain proxy), so with a route set every request of the web
tools stops with Node's words ("A SOCKS route (like Tor) works in the Bob desktop app for now, so I stopped instead of
going direct. ..." or the proxy's), nothing goes direct, and no catch along the way swallows it (e.route); checked
against Node's webGet and in web.rs (a_private_web_route_fails_closed).

Backup search (web-search.js askBackups, ASK, searchBackup's counts) is ported: the services turned on, in the chosen
order, a service already answering a search side by side asked last; each one's key read as secret-box.js keyValue
reads it (the environment's, else the one saved in Settings; the Lab's keys handed in with the settings); the monthly
counts, the caps and the "enough for today" rests in search-backup-count.json in the data folder; with Private web on,
or with another search under way, the services are asked before the free pages. A key never goes in what Bob says
back (it is cut out of a service's words), and never on a command line: a request with a key or a body goes to curl
on its standard input (Fetch::send_web, --config -), which no test runs, so that path is unproven in our lab, as we
have yet to test it against a real service; the tests use a fake web. Checked against Node's searchOnce on 10 made-up
cases in tests/golden/web.json (each service's answer shapes, the order and the Lab's keys, a cap of 0 and a "too
many", a rest kept to the next day, Private web first, a key in a service's error, every service finding nothing,
robot checks with no key), with each request's method, headers and body and the counts file after each case. Node's
quirks kept: a POST that meets a 301 or 302 (and any 303) goes on as a GET with no body, as fetch does; Firecrawl's
"too many" is not tried again after the usual pause (opts.once), and it rests the service for the day. Searches under way and the services busy are kept
with the web state the desk and the routines share (Node keeps them at module level). Difference: an answer that isn't
JSON reads "the answer isn't JSON" where Node gives V8's SyntaxError words; an empty answer gives Node's "Unexpected
end of JSON input".

fetch_page and web_search, as Node runs them, kept: a link Node's URL reads as an address on the home network is
refused; the search for the same facts drops the link's numbers and short words ("2026", "story"), so a link may give no
search at all and only the Internet Archive is tried; a link whose path has a bad %-escape throws "URI malformed" when
it is blocked (sameFactsQuery's decodeURIComponent is outside its try); a link inside a longer text is taken up to the
first space or quote; with "Let me finish robot checks" on, a search page resting after a robot check counts as
blocking (the person path), though nothing can be handed over without the desktop app's window. Differences: no
20-second limit on a look-up (connect timeout only, and Stop); the address parser is WHATWG's for http and https, with
a host in other scripts sent as written (no xn-- form), unproven in our lab, as we have yet to test against curl; a
character code naming half a surrogate pair becomes U+FFFD. In a routine there is no job and no answer, so the blocked
sites are kept under "no-job" and there is no cap on free-page searches, as in Node's callTool.

In the chat (agent/flow.rs, live.rs, facts.rs), Web search is ported with what Bob's loop does around it: the prompt's
link line (linkPrompt) in place of the "Web search is OFF" line; a link in the message opened by the app first
(1.5.60: findLinks, its first link only; 1.5.65: "that page" opens the newest link of the last four messages), shown
as a normal fetch_page step and put in the chat as a call with no id; part 1 of a page so opened answered "already
open above" when the brain asks again (1.5.207); the same page and part again in one run answered "Not read again"
(#48); after "I can't" with a link about, the link opened and one more go (LINK_NUDGE); and Facts first
(facts-first.js, off by default: factsFirst 'high' for High and Max, 'all' for every level): the quiet step that
writes down what he remembers (its tokens not shown, the reply kept out of the chat, CHECK_NOTE hidden after it), the
send-back when an answer has no look-up behind it, and the app's "not checked" line when no source was read; his own
review at High and Max with Effort on one brain checks the sources too and gets the web tools (brain-hats.js). The
desk's web tools run through the brain's Fetch with a connect timeout only, Stop cutting a request under way, and the
web state Node keeps at module level (pacing, robots.txt, the sites that blocked a job) shared with the routines.
Recorded with a fake web (tests/prompts/fake-pc.mjs answers every request to another host from the case's pages,
`web` in cases.json, and logs them as webAsked): web-search, web-link, web-link-again, web-link-earlier, facts-first,
facts-unchecked and web-high, replayed in tests/live.rs (requests, events, saved chats and every request to the web)
and tests/prompts.rs. links and Facts first's checks are compared with Node's own functions on 57 messages
(tests/golden/facts.json from tests/prompts/gen-facts.mjs). Node's quirks kept: a bare address is a link only with
one of web.js's 33 endings (lights.example/guide is not, so the brain opens it itself); every web result counts as a
source read for Facts first (the outside-text marks put in front of it hide "No results" from webSourceRead's
pattern), so "not checked" only shows when no web tool ran or one failed with an error; a trace step names the brain
on the status line (none before the first brain loads). "Read what you were given" (readFirst) is refused by name.

Document words (agent/doc_text.rs, doc-text.js) are ported whole: the zip read in memory with Node's caps (50 MB a
file, 200 MB unpacked, 200 times an entry's packed size, 2,000,000 characters kept), Word, Excel, PowerPoint,
OpenDocument, EPUB and RTF, and PDF with its page tree, object streams, font maps (ToUnicode), glyph widths, ASCII85
and Flate (a stream cut short gives the words before the cut, as Node's Z_SYNC_FLUSH retry does). His patterns are
copied as written and read as JavaScript reads them (its \s, its ASCII \b; a PDF and an RTF file as Latin-1 bytes).
Checked against Node's own docTextFrom and pdfPages on 72 made-up documents (tests/golden/doctext.json from
tests/prompts/gen-doctext.mjs: Bob's own test documents, the corners of his reader, and LibreOffice-made Word, Excel,
PowerPoint, OpenDocument, EPUB, RTF and PDF files in tests/golden/docs, made from the made-up .fodt, .fods and .fodp
there), all the same, errors included. Used by compare_files and fetch_page; read_file's documents and "Find in my
documents" stay with docTools, which the chat still refuses by name. Node's quirks kept: "&constructor;" reads as
"function Object() { [native code] }" (his entity table is a plain object); an indirect /Length (`12 0 R`) is read
as its first digits, so the stream runs to "endstream"; a broken %-escape in an e-book's chapter list stops with "URI
malformed". Where Node has no answer to give: a lone half of a UTF-16 pair left at the end reads as U+FFFD; a cell
reference past column 1,048,576 is read there (Node grows an array until memory runs out); a font map range with
codes past 2^53 is skipped (Node's loop never ends).

SQL (query_data's SELECT and SQLite files, make_chart's SQL) stays Unsupported by name. Node runs it on node:sqlite,
which ships inside Node; the Rust way is rusqlite with its `bundled` feature, which builds SQLite's C source with the
target's C compiler. Tried here (rusqlite 0.32, bundled): the Linux build and clippy pass, but neither cross target
the kit checks builds. x86_64-pc-windows-gnu fails in libsqlite3-sys's build script with `failed to find tool
"x86_64-w64-mingw32-gcc"`, and with CC=clang and --target=x86_64-w64-mingw32 with `'stdio.h' file not found` (no
MinGW headers here). aarch64-apple-darwin fails with `cc: error: unrecognized command-line option '-arch'` (and
`-mmacosx-version-min=11.0`), and with CC=clang with `'bits/libc-header-start.h' file not found` (no macOS SDK). So the
dependency isn't added: a kit that can build both (a MinGW cross compiler and a macOS SDK, or a pure-Rust SQLite) is
needed first.

Node's quirks kept (a routine's tool box sends only the table's fields, which for some tools are not the names the
tool reads):

- calculate gets `expression`, but reads `sum` or `value`, so a routine's calculate step always fails with "There was
  no sum to work out." (after its second try, as a look).
- compare_files gets `a` and `b`, but reads `first` and `second`, so it always fails with "Give the full path to both
  files."
- query_data gets `path`, but reads `file`, so it always answers "Give the full path to the file." without an error,
  and the step goes on with those words; make_chart likewise answers "Give a file or a table of numbers to draw."
- The calculator's word "constructor" is a function (Object): constructor(x) gives an exact x back, and a decimal inside
  it fails with "Cannot mix BigInt and other types, use explicit conversions" (in Node, often at the next step); a unit
  named "constructor" or "__proto__" counts as a temperature.
- make_chart's "Chart" in the words and file name when no title is given, though the drawing's title is the file's
  name; a chart's file is named by the UTC day.
- sin, log and the other Math functions come from this computer's maths library, which may differ from V8's in the
  last bit; answers are rounded to 15 digits, so the shown digits agree, unproven in our lab, as we have yet to test,
  for every input.

## Engine installs and updates (engine_install.rs)

engines.js installEngine, installOverlay, fetchMissing, goBackEngine and removeEngine, run by the shop (shop.rs) for
an `engine:<id>` download as ModelShop does: one engine at a time beside the model downloads, the phases finding,
downloading, checking, unpacking and done, Pause noting "Paused. An engine starts over when resumed.", and the
finished entry's note `<archive> (<version>)`. `engine:<id>@newest` takes the newest build instead of the tested
one, `engine:<id>@missing` fetches only the files an incomplete update was waiting for. Before llama.cpp or Brain
Engine changes, Bob's engine is stopped (the status engine and the chat desk's link, Brain::stop_engines).

- The release is found as Node finds it (the tested tag, else the last 15 releases), its archive picked for this
  computer with the CUDA runtime beside it on Windows and x64 Linux with an NVIDIA card. The download is allowed only
  from Hugging Face and GitHub (github.com, githubusercontent.com), and the host it ends at is checked again. It is
  checked against GitHub's sha256 digest or the pinned one (needsPin engines refuse a tag or sum that doesn't match),
  unpacked with tar (unzip for a .zip on Linux), moved up out of build/bin, its libraries lifted next to the program,
  made runnable, and checked for missing parts: an update that lacks the program or its ggml and llama libraries is
  kept aside in `<folder>.incomplete` with bob-incomplete.json until @missing brings them. The tried build (Windows:
  a signed program that answers --list-devices) goes in with the old one kept in `<folder>.previous`; bob-<id>.json
  marks it and a manual engine-blocked.json is cleared. Brain Engine goes on top of llama.cpp's tested build.
- Go back swaps the folder with its .previous copy and writes engine-blocked.json (manual) or clears it when going
  back again; Remove deletes the folder with its .previous and .incomplete copies. Both answer 403 from another
  computer, 409 with Node's reason, and `restart` true for llama.cpp and Brain Engine.
- Tested in tests/engine_installs.rs against a fake GitHub on this computer (its API pages through `Outside`, release
  links redirected to githubusercontent.com, tar played by the fake): the tested build in, an update keeping the old
  one, Go back twice and Remove; an incomplete update held aside and finished by @missing; Brain Engine over
  llama.cpp; damaged, unchecked, off-site and untrusted-redirect downloads refused; Pause and Resume. Never the
  internet: Node only downloads from GitHub, so installs are not in parity. Parity covers Go back and Remove on the
  engines home.

Differences from Node, and Node's ways kept:

- GitHub's API is asked through `Outside` with a connect timeout only (Node allows 30 seconds in all), and the archive
  is streamed with a connect timeout and the two-minute quiet guard, never a whole-request timeout.
- Redirects are followed by hand (up to 20), with the final host checked as Node checks it.
- On Linux, a .zip is unpacked with the computer's unzip; without it, with Bob's own unzip (zip.rs, a port of zip.js:
  stored and deflate entries, unsafe names, links and zip bombs refused with Node's words) into `<folder>.unzip`,
  then copied in, as in Node.
- Folders are read in name order (Node takes the system's order), and tar runs without a working folder of its own
  (it is given the target with -C, as in Node).
- @missing with no version noted keeps Node's note "<archive> (null)".
- Node works out its engine paths (llamacpp.exe) once at start, so after Remove of Brain Engine its GET /api/models
  still says brainsNow "brainengine" until Bob restarts (the answer says restart: true); Rust reads the folders again
  on each call. The engines home asks GET /api/models before that Remove.
- The engine keeper is its own group (below).
  Windows' trial run and CUDA runtime are unit-tested only: unproven in our lab, as we have yet to test, on Windows
  and Mac.

### Bob's own installers and the set-ups after a download (engine_install.rs, workshop.rs, zip.rs)

In the same cut-over group ("model-writes"), so off by default. What they download is pinned in
data/engine-releases.json "setups" (tools/engine-releases.mjs, from office-pins.json, openscad-pins.json, audio.js
PINS and OWN_PYTHON, model3d/sources.json and addons-pins.json); the shop holds a copy that tests replace
(`Shop::use_pins`, as Node's tests pass `pins`).

- OpenSCAD (installOpenscad): only the pinned download for this computer (scadPinFor: files.openscad.org, a sha256),
  through grab with OpenSCAD's own host list (the first and the final host both checked), into
  agentDir/openscad-download, then a zip unpacked by Bob's own unzip into `openscad.unzip` and moved into place as
  agentDir/openscad (a deliberate difference, below), an AppImage moved in and made runnable, the program found as
  Bob's own (findOpenscad) and bob-openscad.json written.
- LibreOffice (installLibreOffice, Windows): only the pinned installer from The Document Foundation's archive
  (downloadarchive. or download.documentfoundation.org), checked, then `%SystemRoot%\System32\msiexec.exe` with the
  line `/a "<msi>" /qn TARGETDIR="<folder>"` passed exactly as written (`Outside::start_line`, runner.rs start_line:
  CommandExt::raw_arg behind cfg(windows); elsewhere it answers ENOTSUP), 20 minutes at most, as Node's execFile with
  windowsVerbatimArguments. msiexec /a makes an administrative image: files only, no install and no admin rights, so
  there is no UAC prompt and nothing to say about one (Node says nothing either). Failing, Node's words with the exit
  code ("Windows couldn't unpack LibreOffice (1639)...").
- The set-ups after uv is in (engines.js `after`, run after the program check and before the marker, as in Node):
  audio.js setupWorkshop (ACE-Step 1.5's zip from codeload.github.com at its pinned commit, `uv sync` in it, the sound
  effects' Python, PyTorch and AudioLDM 2), setupVoice for Kokoro and Chatterbox (with the overrides file), and
  model3d.js setupModel3d (Python 3.12 checked with --version, PyTorch, the add-on wheels through grab with
  addonAllowed, `--no-deps`, the runtime packages, TRELLIS.2's zip, the weights through Bob's runner with HF_TOKEN
  from the environment, GATED words, ready.json with two spaces). findSystemPython and getOwnPython as Node's: the
  saved Python, Bob's own, the usual places (asked through `Machine::outside_exists`), `py -3.12`/`-3.11`, uv's
  Pythons under APPDATA, Program Files; else `uv python install` (Mac, Linux) or NuGet's signed package checked and
  unpacked by Bob's own unzip (Windows). uvEnv, the progress lines shown as `detail`, the phases (`setup` added) and the
  one retry after Smart App Control's 0xc0e90002 are Node's; explainSetupError turns that code into plain words.
- uv and Python run through `Outside::stream` (runner.rs stream): output from both streams handed over piece by piece
  as it comes, split into trimmed lines per piece (a line cut between two pieces counts as two, as in Node), the last
  3000 characters kept (4000 for the 3D workshop) and the last 400 (500) shown on failure, no time limit, Pause and
  Cancel stopping the program ("Stopped."). Bob's environment with the step's keys on top.
- Tested in tests/engine_setups.rs against fake servers and a fake uv, Python, runner and msiexec (each run kept with
  its folder and environment): Kokoro with Bob's own Python from `uv python install`, Chatterbox after it; the audio
  workshop with ACE-Step's zip, a retry after Smart App Control and its plain words when it blocks twice; Windows'
  NuGet Python (and a damaged one refused); the 3D workshop through to ready.json, and a gated model; OpenSCAD's pin,
  host and redirect checks and its install; LibreOffice's exact msiexec line, its failure words and an off-site pin; a .zip engine on
  Linux unpacked by Bob's own unzip. runner.rs tests stream with a real program (this test binary again): its lines,
  code, tail and a stop. Unproven in our lab, as we have yet to test, with the real uv, msiexec and downloads, and on
  Windows and Mac.

Node's ways kept (quirks):

- After a failed step, what Node leaves stays: the download folders, ACE-Step's or TRELLIS.2's zip and temp folder when
  their project isn't in it, a .part file.
- Node puts the Python it found into its live settings (cfg.audio.systemPython) for the rest of its run; here it lives
  for the set-up only, and later reads come from ready.json's `python`, which is the same Python once a step is marked.
- ready.json is extended as Node extends it: what was there stays, `at` keeps its place; a ready.json that isn't an
  object is started afresh (Node would fail on a null one).
- An error naming Python or Smart App Control is not tried again (the shop's hopeless list).

Differences:

- OpenSCAD on Windows gets in here, on purpose. In Node it never does: installOpenscad makes agentDir/openscad and then
  asks zip.js unzip to unpack into it, and unzip refuses a folder that is already there ("<folder> already exists."),
  leaving the checked download in openscad-download. Bob takes security fixes only, so Lightsmith fixes it itself, the
  way grab does: the old folder is removed, the zip unpacked into `<folder>.unzip`, and that folder renamed into place
  (copied in when a rename is refused). The AppImage path (Linux) is Node's. tests/engine_setups.rs checks the install
  succeeds, is marked and replaces an older folder.
- ACE-Step's and TRELLIS.2's code downloads have a 15-minute limit in Node; here a connect timeout, the two-minute
  quiet guard ("The download stopped coming...") and Pause or Cancel, with the file streamed to disk instead of held
  in memory. Their redirects are followed by hand as grab's are.
- Node's audio.js run leaves uv's standard input open; here it is closed after the (empty) input.
- The answer to Download is the download's progress as startDownload left it, kept when the shop starts it, as
  Node's `pub` is (before this, a download over in a few milliseconds could answer its finished line instead).
- findSystemPython on Windows skips uv's Pythons when APPDATA is not set (Node would look in a folder relative to its
  working folder).


## The engine keeper (engine_keeper.rs)

engine-keeper.js EngineKeeper, run when bob-core names the background group "engine-keeper" (it has no routes; groups()
lists it so --rust accepts it). One thread (loops.rs): withBob after 5 seconds, the first look 2 minutes after start
(always a check), then a look every hour, every 10 minutes while an update waits, with a check when the last one is 23
hours old. Brain::stop ends it at once.

- Candidates are llama.cpp and Brain Engine where Bob has his own copy: a build for this computer, its own folder, the
  program in it and a marker with a version. llama.cpp moves only up to the tested build (b<number> compared), with
  no question to GitHub; Brain Engine goes with Bob: when its marker differs from the build this Bob names
  (package.json bob.brainEngine, now in data/engine-releases.json with the tested llama.cpp build), GitHub is asked
  once, through releases.rs latest_engine, and the named build comes at start whatever the switch says. Where Bob
  names no Brain Engine build (a Mac, arm64 Linux), the daily check follows GitHub's newest. A build Bob went back
  from (engine-blocked.json) or one Windows stopped (engine-blocks.json) is left alone.
- An update waits while Bob works (a job runs or waits on the desk), while a download runs, or while a brain is loaded
  on the engine Bob's brains use; it says so once. Then it goes on the Downloads list as `engine:<id>` through the
  shop (shop.rs, engine_install.rs), and the keeper follows that entry and says when it is done or failed, with the
  plain note when Engine update notes is on. Bob's words go to the logbook ("settings") and to every open window as
  an announce event.
- engine-updates.json keeps lastCheck and lastError as Node writes them (two-space JSON). GET /api/settings shows the
  keeper's own view (with the updates waiting) while it runs here, and the file's otherwise; POST /api/settings that
  switches it on checks at once on another thread and answers without waiting, as Node does.

Differences and not ported:

- Node's "the Lab is busy" is not asked: the Lab's jobs are not ported. Node counts a chat turn as busy; the Rust desk
  counts a job running or waiting. A brain is loaded when the status engine or the desk's engine holds one; the
  routines' second engine (beside the main one) is not counted.
- The real outside (GitHub, the shop) is not exercised by the tests, which would reach the internet through the shop's
  install; it is built from the parts tests/engine_installs.rs covers. Unproven in our lab, as we have yet to test,
  on a real home.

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
  generated from Bob's engines.js: `node crates/brain/tools/engine-releases.mjs <bob>/app` writes `data/engine-releases.json`.
- Parity homes place, place-turbo and place-ollama hold brain files with real-shaped headers and no weights (dense and
  made of experts, hybrid ones that keep a chat memory in only some layers, quants from Q3 to Q8 and MXFP4, sizes up to
  22 GB as sparse files), written by `node crates/brain/tools/place-fixtures.mjs`, and a stand-in llama-server that only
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
- Bob's own ears (engine/ears.rs, the only other Lamplight start beside engine/server.rs): one llama-server with
  voice.rs `ears_cmd`'s arguments, started through `Outside::keep`, /health asked every 300 ms for up to two minutes,
  and stopped after ten quiet minutes (looked at every half minute with the voice workers) or as soon as Gaming is on.
  Node gives one hearing 90 seconds in all; Lightsmith's rule is a connect timeout only, and when the call can't
  connect /health is asked: if the ears answer, the hearing is asked once more, else Node's "fetch failed" comes
  back. Node starts the ears below normal priority; Lightsmith doesn't change priority yet (the ears already keep to
  half the processor's threads and stop in Gaming mode).
- Ollama's hearing, an address in config.json and xAI are web calls through `Fetch::send_web` with a connect limit
  only (Node: 90, 60 and 30 seconds in all). A form (the address, xAI's hearing) is written as undici's FormData
  writes one; its boundary is Lightsmith's own. curl gets a body that isn't text, or is longer than 64 KiB, from a
  file only this account can read, taken away when the call ends (outside.rs `SentFile`).
- Talk with Bob through xAI: the way is xAI when talkCloud is "xai" and a key opens (environment first, then
  keys.json through the locked box); a locked key the box can't open counts as no key, as Node's keyValue gives "".
  The key is never in an answer, a log or a command line.
- Node behaviour kept: with xAI picked and a key saved, Talk with Bob asks xAI on the internet first, so the parity
  homes never send a talk recording to a home with an xAI key.
- Node behaviour kept: a reply that is only code is read aloud as "(code)" (the code fence becomes those words before
  the empty check, so "Nothing to say." never comes from it); an unclosed code fence pairs its backticks with the next
  ones as inline code; links become "a link" only with something after "://". Chatterbox's label says
  "voices\bob.wav" with a backslash on every system. A sample made here counts as out of date only for Chatterbox,
  when bob.wav is newer.

## The Lab (lab.rs)

- The fixed lists come from Bob's source through `node crates/brain/tools/rest-tables.mjs <bob>/app` (data/rest-tables.json:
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
  `node crates/brain/tools/lab-fixtures.mjs` as "<name>.sparse-<bytes>" (stretched to their real size by the parity test).
- GET /api/lab/pipelines is lab-step-run.js pipelinesView with lab-pipelines.js (listPipelines, pipelineProgress,
  pipelineScores, packBlocks, blockDraft, protocolPipeline). Node behaviour kept: a step whose name Bob doesn't know is
  left out of the blocks, so the rented steps on either side of it are packed into one rental. A run counts for a step
  only when its place in the pipeline is a whole number (a place written as "2" never counts) and it ran that very
  step. A skipped step stays skipped unless its latest run is done, and a cost that isn't a number counts as 0. Run
  records and pipelines are read with a byte-order mark dropped (lab-runs.js and lab-pipelines.js do; GET
  /api/lab/runs now does the same). The whole protocol lists the steps the Forge has scripts for, so a home whose only
  Forge sits in Bob's source differs (see above); the parity homes name their Forge.

## The Lab's file jobs (lab_jobs.rs)

- POST /api/lab/recipe is lab.js saveRecipe with lab-measure.js cleanRecipe; the method templates' names come from
  public/lab-templates.js through rest-tables.mjs (`lab.templates`). Node behaviour kept: the answer is the whole list
  as built, while recipes.json keeps only the newest 50; a recipe of null fails with JavaScript's TypeError words, and
  a recipes.json that isn't a list does too; a keep count is kept as it came when it has a fraction (3.5); a cut sent
  as a list counts as a cut ("busiest", keep 1); strong skills are made text before duplicates go, so 5 and "5" are one.
- POST /api/lab/save is saveResult: Markdown, CSV (no foot line), JSON or a PNG the page drew, named
  "<title slug>-<UTC stamp to the second>.<format>" in <lab>/results, with Bob's version label and, when asked, the
  hardware line (the card from the settings, the memory from `Machine`). A picture whose base64 has letters after its
  padding answers 501 (unproven in our lab, as we have yet to test how Node's Buffer reads one).
- POST /api/lab/compare is compare with compareTable and compareCsv. Without `save` any device may ask, as in Node;
  `save` "csv" writes CSV with Windows line ends, any other truthy value JSON (spaced by one). Node behaviour kept: a
  key that is an array index ("7") sorts first in its record, as JavaScript orders an object's keys; the difference
  column needs two records whose values are both numbers, and "(+N%)" is left out when the first is 0; a template name
  Bob doesn't know shows as it is.
- POST /api/lab/engine and /forge/allow are setLabEngine (anything but '', brainengine or llamacpp saves '') and
  allowForge (`on === true`).
- POST /api/lab/mypack/import is importMyPack with cleanMyPack. Node behaviour kept: a check named after something
  every JavaScript object has (toString, constructor, valueOf and the like) passes the check test and is saved with
  its "a" as it came. Answered 501 before anything is written: a pack whose text isn't JSON (V8's own words for why;
  empty text, "Unexpected end of JSON input", is ported), and a pattern check whose pattern this port can't be sure
  JavaScript takes (inline flags, \p, \b, back-references, braces, lookarounds and the like); unproven in our lab, as
  we have yet to test the patterns it does take against V8 beyond the parity home.
- POST /api/lab/challenge/log is challengeLog: the log of a Challenges run (looked up in the run list as Node holds it
  right after a start), its first 2000 rows, or saved as CSV (a cell starting with = + - or @ gets a ' and quotes) or
  JSONL. A log with one line that isn't JSON counts as no log.
- POST /api/lab/set and /set/remove are setLessons and removeLessons with lessonCard. Node behaviour kept: `from`
  is used as it came, so "0" with limit 3 pages to card 3 ("0" + 3 = "03") and "2" with 50 to card 250; a lesson whose
  messages aren't a list fails the page it is on with "msgs.find is not a function"; keys are compared as text, so
  "undefined" takes out every lesson with no key, and a number key matches a text one. A build.json whose feedback or
  dropFiles has another shape answers 501.
- POST /api/lab/ladder/delete is deleteLadder: the running files the ladder made inside its own folder go (with
  imatrix.gguf); a path outside it, the folder itself and a first part starting with ".." are left; a folder named as a
  file is counted but not removed (fs.rmSync without recursive refuses it); the folder goes when it ends up empty.
  A file named without its whole path answers 501 (Node would read it from its own working folder).
- POST /api/lab/use is use: lab/made.json gets the entry (its family, category, jobs and licence from the brain it was
  made from, left out when that brain is gone), settings get the files under llamacpp.models, and runs.json is written
  again from the run list as Node holds it, so a run left running is saved as failed. A run with no files fails with
  JavaScript's TypeError words, as in Node.
## The Forge tab (forge.rs, lab_library.rs)

- The fixed lists (the ways to make a brain and those left out, teaching jobs, preference kinds, ways of thinking and
  their clashes, the personality rows, the estimate's rates, the console's help and the rental cards) come from Bob's
  source through `node crates/brain/tools/forge-tables.mjs <bob>/app` (data/forge-tables.json). Run it again when Bob changes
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
- The forge-tab-odd home's forge-live.json names a log file that is missing. A log given as a number would make Node
  read that file descriptor and hang, which no test should do.

## Rented brains (rent.rs)

- The services, cards and card counts come from forge-tables.json's rent part (crates/brain/tools/forge-tables.mjs).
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
- Jobs on what is hired (rental_run.rs, agent/live.rs, tests/rentals.rs with stand-in services; Node and Rust can't be
  compared through a real service). Different on purpose: machines are named `lightsmith-rental-...`, so neither app
  stops the other's; each machine gets a random key of its own (Bob starts them open to anyone with the address);
  machines are stopped when the app closes; `hire_brain` lets the model say its one line instead of ending the turn
  with the tool's text as the answer; a list at a plain http address is read for the price; the words.
- Untested here: Check the price and Find it against a real service's model list, and Node's plain-http model lists
  (Rust answers 501 for an address that isn't https); unproven in our lab, as we have yet to test.

## The Lab's plans (lab_plans.rs)

The plans say what a Lab job would do and what stands in its way, before anything runs. The fixed lists (the Lab
test's parts, the templates with their Forge fields, the cut recipes and devices, the estimate's rates and the rented
cards' prices) come from Bob's source through rest-tables.mjs (`labPlans`). Paths in a plan's text are the computer's
own (`Machine::path_text`). Node behaviour kept:

- POST /api/lab/plan is lab.js plan with lab-plan.js planRecipe. The recipe is cleaned twice (plan, then planRecipe),
  so a lesson set picked by name reads as its file. A brain file the Lab can't read stops the plan with "Couldn't read
  <name>'s file" and no `text` at all (Node's plan has none then); a brain whose file isn't there plans with no facts,
  so its problems say "(undefined)" where the file type would be. Show the recipe's text is left out ('') for another
  device, as are the commands. A template's Forge fields are printed as JSON.stringify spaces them (by one).
- POST /api/lab/estimate is lab-recipes.js estimateFor with lab-estimate.js. It plans first, then reads the brain
  again without a catch, so a file the Lab can't read answers 400 with the reader's words. Past step times come from
  the run list as Node holds it right after a start (a run left running counts as failed); a step time written as text
  counts. A cut planned on a brain whose file isn't there has no size, so spaceGB is null (NaN in Node).
- POST /api/lab/write/plan and /build/plan are planWrite with cleanWrite and planBuild with cleanBuild:
  `Math.round(Number(count) || 500)` (so 0.3 rounds to 0 and the floor of 100 applies), a write.json or build.json read
  with JSON.parse (a byte-order mark makes it missing), the builder's samples shown as the lesson viewer shows them
  (a sample whose messages aren't a list answers 400 "msgs.find is not a function"). The builder's file is named even
  for another device, which gets 403 there before it.
- POST /api/lab/ladder/plan makes <Bob's models>/lab/playground first (fs.mkdirSync) to read the disk's free space
  there, as Node does; none picked or an empty list means every size; a brain the Lab can't read adds the reader's
  words as a problem and plans on.
- POST /api/lab/step/check and /protocol/check: a step or tool named after something every JavaScript object has
  (toString and the like) finds no step form, as in Node; for the protocol it answers 501, since Node then hands a
  function to path.join. The sweep picks held-out lessons by MD5 as expert-sweep.mjs does (hash.rs md5_hex); a
  toolsets.json that isn't an object or a list, or is empty, is "empty"; a tool set named in a lesson is looked up as
  a property, so names like toString count as there; a lesson that is null answers 400 as Node's TypeError does, and
  a held-out lesson whose messages aren't a list answers 501.

## The usage map read back (lab_usage.rs)

These read the counts the usage map or Peek inside already saved (<lab>/usage/<brain id>/peek-counts.json); nothing
here counts, serves or switches. Node behaviour kept:

- POST /api/lab/usage is usageView with usageLists and coverageKeep: a tally is read with JSON.parse (a byte-order
  mark makes it missing), a tally with things but no brain answers 400 with Node's TypeError ("Cannot read properties
  of undefined (reading 'experts')", or of null), and the "kept" lines are the brain's first four cut sizes below its
  expert count, each thing weighed the same. Two brains on the same file are one brain (the first), as in labBrains.
- POST /api/lab/peek is peekView with the switch card, asked from any device; another device gets keepFile '' (added
  even when there is no tally). The live switch's "this build doesn't report its experts" comes from scanning the
  engine program and the llama libraries beside it for the trace fields, as traceBuilt does, unless a Peek inside
  question has already found out (peekTraceOk, held by the Lab since POST /api/lab/peek/ask is ported). A router
  bias counts only as one F32 or F16 row per layer; the switch note's layers come in JavaScript's key order (number
  keys first) and a layer whose list is text counts its letters.
- POST /api/lab/recipes/apply is applyRecipe: the budget is the card less 1.5 GB (16 GB when none is known), sizes use
  JavaScript's float order, the newest lesson set with lessons is used when none is picked, and a usage map (this
  computer only) writes recipe-<id>-<K>-keep.json, compact. The heal hours are the rented estimate's teach-back time,
  times 1.3, rounded up. Another device is counted on its lessons and sees no keep file.
- POST /api/lab/peek/keep is peekKeep, this computer only: a lit-up set writes <brain>-lit-keep.json spaced by one
  (lab-measure.js writeJson), with as many experts per layer as the most lit layer or the brain's experts used;
  otherwise the usage map's keep file must exist. Counts that aren't lists of numbers answer 501 by name.

## The home ways and guard practice (lab_home.rs, lab_guard.rs)

- POST /api/lab/home/plan is planHome with lab-merge.js planMix, canMix, planStack and stackLayers and
  lab-refusals.js planRefusals. The jobs that follow the plan are "The home ways as jobs" below. A
  brain the Lab reads as nothing answers 400 as Node's TypeError does ("reading 'fullSize'"). A way to mix that
  isn't one of the three is a smooth blend; a stack range is floored, read with Number (so "1" counts and null is 0),
  and its words show the range as given; a null range is the TypeError's words as a problem; the per-layer settings
  check reads every array as long as the brain has layers, tokenizer ones aside; the problems are given once each.
  The licence notes read the brains' licences as found (own brains have none). The free space is read where the new
  brain would go, after making the Lab's models folder, as Node does. Asked from any device, as in Node.
- POST /api/lab/guard/save is guardLesson with saveGuardLesson. A setting or style is looked up as a property of the
  guard's tables, so names every JavaScript object has (toString and the like) count as listed, as in Node. The
  lesson's id is "guard-" and the time in base 36; the parity test reads one near the call as <NOW>.

## The Lab's job runner (lab_run.rs, lab_cut.rs, lab_quiz.rs)

- POST /api/lab/start is lab.js start and go with defaultSteps; POST /api/lab/stop is stop. The checks come in Node's
  order (the Lab on, room, a job already running, Gaming, the plan's first problem, Bob's brain on the card) and answer
  400 with Node's words; another device gets 403. The run is `lab-<time in base 36>`, goes on the run list and is
  saved at once; each step says running and done (with its time) on the events stream as `{type: 'lab', run}`, and
  the job ends with `{type: 'lab-done', name, ok, score | error}`. runs.json keeps the newest 50, spaced by one.
- The run list is read from runs.json the first time a brain needs it (a run left running then is marked failed with
  "Bob closed while this was running.", as Node does at start) and held from then on; GET /api/lab and the routes that
  read runs (estimate, Challenges log, Use in Bob) read the held list, and Use in Bob marks the held run used.
- The steps: lessons (lesson-skills sorting as lab-plan.js lessonSkills, the 20000- and 4000-character rules),
  count (llama-imatrix with --fit on, again with -ngl 0 when that fails and Stop wasn't pressed), Try it first
  (Brain Engine with POST /expert-mask, the Lab test with every expert and with only the kept ones, stopping when the
  kept ones score more than 10 below), cut (lab-gguf.js writeGguf or lab-fold.js foldGguf, ported in lab_cut.rs),
  reader (copied, or written again without sight or hearing), imatrix, quantize, test and compare (llama-server on
  the card, then on the processor; Brain Engine when it answers GET /expert-mask). Then lab-report.json, measure.json
  and measure-parent.json (lab-measure.js measureRecord, with a SHA-256 read in pieces that Stop can end).
- Programs: lab-plan.js run keeps the last 3000 characters, and its errors read "Couldn't start <name>: ..." and
  "<name> stopped (code N): <last two lines joined by ' | '>". startServer waits for /health, asked every second for up
  to ten minutes per try, and says "The brain didn't start in the Lab test. llama-server said: <last three lines>". A
  server is stopped when its step lets go of it, on success, failure, Stop or a panic: asked first (SIGTERM), made to
  after five seconds. A tool run is ended at once when Stop is pressed. Windows gets no console window, as windowsHide.
- Divergences, on purpose:
  - No whole-request timeout on a brain's answer. Node's Lab test gives each question 180 seconds; here each answer is
    streamed (`"stream": true`) with a connect timeout only, and a quiet server is asked /health before it is called
    lost (agent/stream.rs), as the rule for every brain call says. An answer that is merely slow is waited for.
  - Thinking is off for every Lab test question (`enable_thinking: false`, as Node sends), with no thinking budget.
  - No sandbox: Node runs the coding answers in its sandbox when one holds (Nov 11); Lightsmith has none yet, so coding
    answers are judged by their pattern, as Node does when the sandbox can't start (codeChecked false).
  - The failure line in lab.log is "failed: <message>"; Node writes the error's JavaScript stack there.
  - "Bob's brain on the card" is the brain Lightsmith's own engine holds (agent link `current`); Node asks its engine
    for every loaded brain using the card. With `unload`, the engine lets go of it first.
  - The Forge console's load asks the same check (lab_console.rs, lab_run::card_check).
  - Peek inside's engine is let go of before a job, as in Node (lab_peek.rs holds it).
- Node behaviour kept: the folded-experts number in the report is summed over every layer while the log line says
  "per layer"; a fold with no counts (an expert list) adds Node's note and weighs each kept expert half; a skill with
  too few lessons is counted on all of them and noted; Try it first's full score stands in as the compare score
  (engine Brain Engine) when there is no compare step; the measure record's settings line is Node's fixed text.
- Lesson files of unusual shapes (a null lesson, messages that are not a list) fail with the words V8 would give;
  that wording is unproven in our lab, as we have yet to test it against Node for every shape.

## Challenges and the ladder (lab_packs.rs, lab_challenge.rs, lab_ladder.rs)

- POST /api/lab/challenge is lab-challenge.js start and go: the brain's server once, then each ticked pack (the 6 core
  packs, the 28 extra ones and own packs) as many times as `repeats` says, seeds counting up from the asked one. The
  pack tables, patterns, guard asks, facts sets, stop words, own-pack checks, bench and wobble settings are generated
  from Bob's source into data/lab-run-tables.json (tools/lab-run-tables.mjs); the checks that are functions in Node
  are written by hand in lab_packs.rs, by pack and place. Each answer goes to challenge-log.jsonl (q and answer cut to
  4000 UTF-16 units), progress is broadcast at most every 2 seconds, Straight facts' lesson sets are written once,
  llama-bench runs after the server is stopped (`-p 512 -n 128 -r 3 -o json -fitt 1024`), and the scoreboard is merged
  only for a ranked run, the wobble beside it only for a wobble run.
- POST /api/lab/ladder is lab-ladder-jobs.js: planLadder (shared with /ladder/plan), tune.txt and score.txt, one
  imatrix (20 chunks), then each size: llama-quantize with the imatrix, llama-perplexity when the engine has it
  (`--fit on`, again with `-ngl 0`), and the Lab test; ladder.json keeps the rungs and files and the report holds the
  table and what was seen. POST /api/lab/ladder/ask starts a server per size (4,096 of room), asks the one question
  (300 tokens) and keeps each answer with a whole `<think>...</think>` taken out. /ladder/delete answers "This ladder
  is still running. Stop it first." while a ladder job names that ladder.
- Divergences, on purpose:
  - No sandbox: code, finish and fixbug are always skipped with Node's words for a missing sandbox, and the quiz says
    codeChecked false. Node runs them when its sandbox holds.
  - Thinking is off for every pack question (no budget). Node turns it on when the run asks; a run asked with thinking
    on is still counted as ranked here.
  - Streamed answers with a connect timeout and the /health check, not Node's 180 seconds per question. The odds
    packs read logprobs from the stream's chunks.
  - The server is stopped before lab-done is sent; Node stops it in a finally after.
  - An own-pack pattern that doesn't compile counts as a miss; Node throws there.
- Node behaviour kept: Stop during the brain's fingerprint leaves sha '' and the job still ends done (Node's catch);
  the private packs' last answer carries over between items; a ladder question's job never marks its step failed and
  its lab-done carries no error. Not kept: ownRefusalAsks reads SETTINGS by name, and Node's quirk there (a setting
  named like an Object method) is not copied. Errand files with number-like names come in sorted order in Node
  (Object.keys) and in written order here; whether any errand uses one is unproven in our lab, as we have yet to test.

## Peek inside, the switch and the usage map (lab_peek.rs)

- POST /api/lab/peek/ask is lab-peek-jobs.js peekAsk with lab-peek.js askTraced, readTrace, tallyTrace and
  addToTally, and experts-per-word.js cleanPerWord, sendPerWord and speedGuessWords. The checks come in Node's order
  (the question, the brain, its experts, Keep only these made from the lit counts, experts per word, Brain Engine
  there, a trace found missing before, the Lab on, a job, Gaming, Bob's brain on the card when a new engine is
  needed). Brain Engine is started for the brain (4,096 of room, on the card, then the processor) and held by the Lab
  (lab_run.rs Peek) between questions; the next question on the same brain uses it. Experts per word go first, then
  the mask (checked with checkKeep), then the question, and both are put back afterwards, even when the question
  failed. A question is the Lab's job while it runs (not on the run list), so Stop ends it.
- The held engine is let go (its server stopped, asked first and made to after five seconds) three idle minutes after
  the last question (the timer holds the Lab weakly), when any other Lab job starts, on POST /api/lab/peek/stop or
  /peek/switch, when the engine has no trace, and when the Lab itself goes: the brain stopping drops the Lab and with
  it the server. Unproven in our lab, as we have yet to test: a brain program killed outright (no destructors run)
  leaves the engine running, as Node's does.
- POST /api/lab/peek/switch is switchExperts with lab-switch.js: the brain's own brain let go first (the file
  changes), the keep file from the lit counts or the tally (peekKeep), the brain switched back on, then the experts
  the list leaves off set to -1e30 (F32) or -65504 (F16) in the router bias, the first values saved beside the brain
  first (<file>.experts-off.json, compact). `back` puts back exactly what was there and removes the note.
- POST /api/lab/usage/start is lab-usage.js startUsage and goUsage: a fingerprint, one llama-imatrix count per thing
  (the Lab test's parts, chats, each skill of a lesson set, a file or folder) at the room and chunks countShape gives
  (on the card, then `-ngl 0`), and with `tryWithout` the Lab test on Brain Engine with every expert and without the
  cold and faint ones. peek-counts.json and the keep file are written compact at the end (mergePeek, keepFromPeek).
- Divergences, on purpose:
  - The question is streamed (`"stream": true` on /completion; Lamplight sends the trace with the last piece) with a
    connect timeout and the /health check while it is quiet; Node gives it 300 seconds whole. /apply-template, the
    expert mask and experts per word are small requests with a 30-second read limit, as in Node.
  - Thinking is off for the question (`enable_thinking: false`), as Node asks by default; no thinking budget.
  - A trace row naming an expert number of 65,536 or more leaves that number out; Node would grow the row to it.
  - "A file or folder of my own" takes a whole path only: Node reads a relative one from its own working folder,
    which Lightsmith doesn't share.
  - Stop during a question answers "This operation was aborted" (Node's words for an aborted fetch); an engine that
    is lost says why in Rust's words, where Node says "fetch failed".
- Node behaviour kept: a count equal to the brain's own is not sent; a mask from the lit counts is padded to one size
  with the busiest; the tally adds to the thing "Peek inside" only on the same brain file (by fingerprint), and a
  tally's earlier "tried" is kept. A switch whose list keeps every expert fails after the brain was put back on, so
  the brain is left as it came. The usage map lets Peek inside's engine stay loaded (startUsage has no freePeek). The
  usage map's counter keeps the last 4000 characters of what it wrote to stderr and says "<name> stopped: <last
  line>"; the Lab test's text for a part is read many times over and noted as short; a thing named twice counts once.
  A thing's id is looked up only among the quiz's own parts (Node would also take names every object has).

## Free steps, the protocol and pipelines (lab_steps.rs)

- POST /api/lab/step/run is lab-step-run.js stepRun with STEP_FORMS (pii-scrub, eval-sets) and stepCheck; POST
  /api/lab/protocol/run is lab-protocol.js protocolRun with planProtocol and adoptCleaned (clean, pairs, sweep); POST
  /api/lab/pipeline/go is pipelineGo. Each writes its run record as lab-runs.js does (startRun, finishRun, contentId,
  dropSecrets: <lab>/runs/<id>/run.json and <lab>/index.json, spaced by two through a .tmp file), and its job file
  (protocol/step-job.json or protocol/job.json, spaced by one). The script runs in the model-lab folder, its output and
  errors added to <protocol>/<name>-<time>.log, and broadcasts {type: 'lab-step' | 'lab-protocol', state} at its end.
  A free step that finishes well in a pipeline starts the pipeline's next step when that one also runs here, free.
- The script is held by the Lab while it runs. POST /api/lab/step/stop and /protocol/stop end it (asked first, made to
  after five seconds), and the Lab going (the brain stopping) ends it too.
- Divergences, on purpose:
  - Node runs the scripts with its own program (process.execPath, with ELECTRON_RUN_AS_NODE in Bob's window).
    Lightsmith has no Node of its own: it runs BOB_NODE when the environment names one, else `node` on the PATH, with
    ELECTRON_RUN_AS_NODE=1 always (plain Node ignores it, Bob's window program needs it). A program that isn't there
    ends the step as Node's spawn error does (exit -1).
  - Stop ends only the script the Lab holds. A script left running from before this brain started (its job file says
    running) is not ended by its process number, which may belong to another program by now; its files are still
    marked stopped, as in Node.
  - When the brain stops, a running script is ended; Node leaves its child running. Unproven in our lab, as we have
    yet to test: a brain program killed outright (no destructors run) leaves the script running, as Node's does.
- Node behaviour kept: a protocol step stopped by hand is marked stopped, then its script's own end marks it failed
  ("It stopped (exit null)" where a signal ended it; the run record too), since protocolRun's exit handler doesn't
  look for a stop; a free step stopped by hand stays stopped. stepRun doesn't look at the Lab's own job, and
  protocolRun doesn't look at a free step running. A step's form of null answers "Cannot read properties of null
  (reading 'set')". A record's settings keep the whole form, keys taken out by name and shape.

## The home ways as jobs (lab_home_run.rs, lab_merge.rs)

- POST /api/lab/home/start is lab-home-jobs.js startHome and goHome: the plan (shared with /home/plan, which now also
  counts a running job's name as taken, as Node does), then the Lab's checks, then the way's steps: mix
  (lab-merge.js mixGguf), stack (stackGguf) or refusals (llama-cvector-generator by the difference of means, on the
  card with `-ngl 999` and then with `-ngl 0`, lab-refusals.js readDirections, pickLayers and removeRefusals, the
  reflex and kept-refusals checks on a server of 4,096 of room, and the teach-back lesson set). Then the Lab test,
  lab-report.json and measure.json. POST /api/lab/refusals/try is tryRefusals: the direction, the reflex as it is and
  with the direction held out (`--control-vector-scaled <dir>/direction.gguf:-<strength/100>` over the picked layers,
  counted from 1), nothing written but the direction and its prompt lists in <Bob's models>/lab/refusals/<brain>.
- The prompt lists, the five kept refusals and the teach-back lessons come from Bob's source through
  tools/lab-run-tables.mjs (`refusals` in data/lab-run-tables.json).
- The writers (lab_merge.rs) work as Node does: each weight read as a 32-bit float, every sum and product in 64 bits,
  each result stored back as a 32-bit float, then written in the tensor's own type (F16 rounded as lab-gguf.js
  f32ToF16 rounds, BF16 as encodeFloats). writeGgufFrom pads the file after its last tensor, unlike the cutter.
- Divergences, on purpose:
  - Each reflex and kept-refusals question is streamed with a connect timeout and the /health check, not Node's 180
    seconds whole; thinking is off (`enable_thinking: false`, as Node sends), with no budget.
  - The smooth blend's angle uses the computer's own acos and sin (Node uses V8's). The two agree on every fixture;
    that they agree on every weight of a real brain is unproven in our lab, as we have yet to test.
  - The failure line in lab.log is "failed: <message>"; Node writes the error's stack.
- Node behaviour kept: lab-report.json spreads the run's report over the brain's names, so its `from` is null (the
  report's own). A stack writes every tensor outside the layers first, the output ones included, then the layers.
  Try it first sets the run's progress during its checks without telling the page (the next step's word carries it),
  and with no layer picked its layer range reads "Infinity" to "-Infinity". A run's licence is the brain's as listed
  ('' for one's own brains), and a mix's is both, joined with " + ". A home way's run keeps the whole form, its name
  cleaned. A weight that isn't a number (NaN) sorts as equal to every other in keep what each changed's trim; that
  V8 places it the same is unproven in our lab, as we have yet to test.

## The lesson builder's survey (lab_survey.rs)

- POST /api/lab/build/survey is lab-lesson-jobs.js surveyBuild, on this computer only (the Lab may be off; Node
  doesn't ask): the build form cleaned (lab_plans.rs clean_build, shared with /build/plan), every file under the
  picked items listed (lab-build-read.js listFiles and expandItems), each read (readFile: text, Markdown and web pages
  cut into passages, chat logs into exchanges, documents through LibreOffice up to 40 and the rest counted by size),
  then lab-build-scan.js survey and wouldLearn. Nothing is written.
- Documents are read by Bob's own office-uno.py (Lightsmith doesn't ship one), looked for in `src` of Bob's program
  folder (Machine::app_dir, outside app.asar), with the Python office.js findOffice picks (BOB_OFFICE_PYTHON beside
  BOB_SOFFICE, else one in LibreOffice's program folder, a Mac's Resources/python, or the system's python3), through
  `Outside::start`, one at a time, three minutes each, with BOB_SOFFICE, BOB_OFFICE_PROFILE and PYTHONIOENCODING set
  and PYTHONHOME and PYTHONPATH taken out, as Node does.
- Divergences, on purpose:
  - The helper starts in Lightsmith's own folder, not LibreOffice's program folder (`Outside::start` has no folder to
    start in); on Windows PATH has the program folder first, as in Node, and a second "Path" key is folded into it.
    That this is enough for LibreOffice's Python on Windows is unproven in our lab, as we have yet to test.
  - Which item holds a file is decided part by part (Node tests the start of the lower-case text); every file comes
    from an item that holds it either way, so the skill picked is the same.
  - Shapes that make Node throw a TypeError (a ChatGPT `parts` that isn't a list, a null message in a Claude export)
    are read as nothing, where Node's survey answers 500. JSON that Node reads and serde_json doesn't (a lone
    surrogate escape, nesting past 128) is read as not a chat.
  - A Markdown heading after a lone carriage return (no line feed) is not taken out: Rust's multi-line `^` starts
    lines at line feeds only, JavaScript's also at carriage returns and U+2028/U+2029.
  - Numbers in the plain-words box are grouped as English writes them (2,884); Node's toLocaleString uses the
    computer's language.
- Node behaviour kept: a folder's entries are read in name order off Windows (libuv sorts them) and as Windows gives
  them there. A .txt that reads as a "Name: line" transcript is a chat log even when none of its exchanges is long
  enough to keep (counted as a chat log with nothing in it). Documents past the fortieth are counted as about 450
  words a passage with no text, so after the first such passage the rest count as duplicates. In chunk, the test for
  a full passage adds the last paragraph's words twice, and a thin tail joins the passage before it. A card number is
  held back only when the first long number in the text passes Luhn. A skill named like one of JavaScript's own
  members (constructor, toString) gets no row of its own, and skills named by numbers come first.

## The job queue (lab_queue.rs)

- POST /api/lab/queue is lab-routes.js's queue branch over lab-queue.js LabQueue, on this computer only: add (a
  challenge, a ladder or an fNRI scan, its body kept without `unload`, up to 30 waiting), remove (never the running
  entry), move (one place, between waiting entries), pause, clear (only waiting and running entries stay) or the view.
  The queue is held by the Lab, read from <data>/lab/queue.json on first use with an entry left running marked done,
  and written back after each change (the newest 60 entries). The Lab page (GET /api/lab) shows it as held.
- A look (tick) ends the running entry when its job has, then starts the next waiting one when the queue isn't
  paused, no Lab job runs, Gaming is off and Bob is answering no one (a turn running or waiting on the chat desk, or
  the model shop busy), and, for an entry that waits for quiet, Bob has been quiet ten minutes. It starts the same
  request the page's Start button sends (lab_challenge.rs, lab_ladder.rs) with `unload`. Each look is followed by
  lab-recheck.js recheckTick: the baseline when switched on, the quick quiz queued for the main brain (waiting for
  quiet) when the Lab engine's build changes, and the comparison when that entry is over.
- The timer (`lab_queue::start_timer`, started by bob-core when it runs the "lab-jobs" group) looks every 20 seconds.
  It holds the Lab weakly, so it ends when the brain stops, and is started once per Lab.
- Divergences, on purpose:
  - The look after an add runs before the answer goes back; Node starts it and answers without waiting. The answer
    is the queue as it was before the look either way.
  - With the chat desk not running in Rust (the agent group off), Rust can't see Bob's chats: only the model shop
    counts as busy, and an entry that waits for quiet keeps waiting. Run "lab-jobs" with "agent".
  - Looks never overlap (one at a time per Lab); Node's single thread gives the same.
- Node behaviour kept: an entry's id is `q-<time in base 36>-<four random base-36 letters>`; a label is cut to 120
  characters on one line and is the kind when empty; a note is cut to 200. A starter that answers without a run
  fails the entry with "It didn't start.". A full queue makes the engine check's add fail, and that look writes
  nothing. The check's warning in chat starts with Bob's test-tube sign, as Node's does.

## A lesson set as a zip (lab_export.rs)

- POST /api/lab/set/export is lab-lesson-jobs.js exportSet: each lesson, its source cut to the file's name, goes
  through lab-build-scan.js scrub (the user folder, home-network and Tailscale addresses, e-mail addresses, keys and
  tokens) and the counts of what changed are answered; `check` answers only that. Otherwise `<id>-lessons.zip` is
  written into the folder picked (lessons.jsonl, README.txt, skills.json), through a `.part` file, never over a zip
  already there. The user name is the last part of the home folder, as Node's userName.
- Divergence, on purpose: the zip is written with the standard library alone, so every entry is stored (method 0);
  Node deflates an entry over 64 bytes when that makes it smaller. The files inside are the same bytes. The error when
  a `.part` file is left from before reads as Rust's file error, not Node's EEXIST text.
- Node behaviour kept: the user-folder rule wants a single slash between "Users" (or "home") and the name, so a
  Windows path inside the JSON text of a lesson, where each backslash is doubled, is not caught; the zip's time is the
  computer's local time, two seconds a step.

## Learn, the guard's sandbox and Add a set (lab_learn.rs, lab_library_add.rs, lab_library.rs, lab_hf.rs)

- POST /api/lab/learn/<kind> is lab-learn.js runLearn: tokens, next (the next words and how sure the brain is) and
  temperature (three tries at each temperature), on the brain Bob has loaded now. With the Lab off it is 403 "The Lab
  is off."; a kind it doesn't know, or a brain that isn't ready, is 400 with Node's words. Asked from any device.
- POST /api/lab/guard/chat is lab-routes.js guardChat: one sandbox turn (the system words and up to the last turns,
  cleaned as lab-guard.js cleans them, shared with the guard practice in lab_guard.rs clean_sandbox) on the brain Bob
  has loaded, `{ ok, text, turns }`, or `{ ok: false, why }` when no brain is ready or the engine answers other than
  200 ("My engine said N.").
- "The brain Bob has loaded" (learnBrain) is the brain the chat desk's link holds, so these need the agent group; with
  it off, the cards say no brain is ready. The Lab page's learn, guard and lessons views (GET /api/lab?...) read the
  same live fields now (ready, why, wake, busy, brain, ctx) instead of always idle.
- POST /api/lab/library/add is lab-forge-jobs.js addLibrarySet, on this computer only: a .jsonl or .json file here
  (quotes around the path are dropped), or one file of a Hugging Face dataset (lab-hf.js parseHfRef and hfLookup,
  through the brain's Fetch), made into <lab>/lessons/added-<name>/ (lessons.jsonl, toolsets.json, added.json) and
  broken into parts (lab_library.rs analyze, parts.json). lab_library.rs is the same file as on the Forge branch.
- Divergences, on purpose:
  - The engine calls are streamed with a connect timeout and the /health check while the engine is quiet; Node gives
    them 120 seconds whole (180 for the sandbox turn). Thinking is off for the sandbox turn, as Node asks.
  - Bob's own engine's count of calls in flight (what Keep Bob light reads) isn't raised for these calls.
  - A JSON file that ends too soon reads "Unexpected end of JSON input", as V8 says; other broken JSON reads as
    serde's error, not V8's.
  - The Hugging Face lookup is ported here and on the Forge branch (forge.rs); one of the two goes when they meet.
- Node behaviour kept: a row with the role "constructor" loses its role, and a "__proto__" row is read as `{}`; a
  lesson met twice keeps its first place; a name is cut to 60 characters and a name already used gets "-2", "-3";
  a file's byte-order mark and Windows line ends are dropped; the person's HF_TOKEN goes only to huggingface.co.

## Give it eyes, MTP and how much it can hold, the jobs (lab_senses.rs, lab_turbo.rs, lab_context.rs, lab_play.rs)

- POST /api/lab/senses/{match,check,attach,try,measure,noeyes,plan,save,lessons,forget} is lab-senses-route.js
  sensesRoute (the pure parts from lab-senses.js). Every one but match and plan is this computer's only. A reader is
  a file here, a catalogue reader, one already here (readersHere), a Hugging Face name, file or link, or another https
  link to a .gguf (parseSource); one far away is checked from its first 8 MB (then 48) through the brain's Fetch,
  never downloaded whole for that. Attach is a Lab job: check, the reader used where it is or downloaded into
  <models>/lab/senses/<repo or host>/ (sha256 checked for a catalogue reader, a partial file never kept), then the
  pair registered (made.json, Settings' llamacpp.models, senses/attached.json). Try holds the Lab's job while one
  question is asked on a server of its own; Measure is a Lab job (the picture and sound packs, then the quick quiz),
  kept in senses/measures.json (the newest 200). Forget deletes a reader only when the Lab downloaded it and no
  other pair uses it. Sharpen only writes a Forge plan (forge-plans/<run>.json).
- POST /api/lab/turbo/{plan,start,use} is lab-turbo.js turboRoute through lab-pages.js pagesRoute (lab_play.rs
  pages_post: the Lab off is 403 "The Lab is off."; a request no page knows is 404 "no"; start and use only from this
  computer). Start is a Lab job: MTP off, then on at each guess length, each on a server of its own (the draft beside
  the main brain with the engine's new flag names, card only); results in turbo/<brain>.json (the newest 10). Use
  writes Settings' llamacpp.turbo[<brain>] (null when switched off, as Node keeps it).
- POST /api/lab/context/{plan,start,use} is lab-context.js contextRoute through the same pagesRoute. Start is a Lab
  job on one server (sized for the biggest length, and 8K when the forgetting chat is asked for, plus 1K; flash
  attention and the squeeze's cache type; YaRN arguments when stretched): at each length a haystack with a note at
  a quarter, half or three quarters of the way, asked for the note and then for 100 words; then, if asked, the
  20-turn chat whole and in a 2K window (the turns counted by the server's /tokenize). Results in
  context/<brain>.json (the newest 10). Use writes Settings' brainCtxOn and brainCtx[<brain>] (and brainCtxStretch
  when the size is past what the brain was made for). GET /api/lab/context is the same contextView the jobs plan
  from (lab_view.rs context_view).
- Divergences, on purpose:
  - Each question and answer is streamed with a connect timeout and the /health check while the engine is quiet;
    Node gives a sense question 180 seconds whole and a chat ten minutes; context's token counts are streamed the
    same way (Node: 30 seconds whole).
  - The picture pack's PNGs are stored without compression; Node deflates them. The pixels are the same (a unit test
    compares every picture's rows and every sound's bytes with Node's), so the built-in lessons' PNG files differ in
    their bytes only. The sounds use the computer's own sin: identical to Node's on Linux x86_64; elsewhere that is
    unproven in our lab, as we have yet to test.
  - Shown paths (lessons' folder and file, match's reader paths) go through Machine::path_text.
  - A POST to a senses path Node doesn't know falls through to Rust's own not-found answer; Node answers 404 "no"
    from its page route. GET on a senses POST path likewise. Turbo and context answer 404 "no" as Node does.
- Node behaviour kept: a pair takes over the brain it was made from in the Lab's list (labBrains lists one brain per
  file, the catalogue's first), so that own brain can't be picked again until the pair is forgotten; an own brain's
  jobs are [] (truthy), so a pair with eyes gets ["eyes"], not ["bob", "eyes"]; a forgotten pair's Settings row is
  kept as null; a name in hf: form with "@main" keeps no revision; Sharpen's "brainRepo" must be a whole repo
  (owner/name), and "Qwen/Qwen3-4B@main" without hf: is not one; the time cap note counts 0 and NaN as no cap.
  Context's plan counts any truthy "forget" ("yes") toward the size it must fit, but only true runs the forgetting
  chat; "sizes" may be one number or a list of numbers and number strings.

## Diffusion brains, the runner (lab_diffusion.rs)

- POST /api/lab/diffusion/try and /stop are lab-diffusion.js diffusionRoute's POST half: the Lab off is 403 "The
  Computer Science Lab is off."; from the phone, 403. Try checks, in Node's order, one already writing, a Lab job,
  Gaming, the runner (llama-diffusion-cli in the built-in engine's or Brain Engine's folder), the brain (a GGUF of a
  diffusion kind), the question (trimmed, the first 2000), then Bob's brain on the card ({ needUnload, names }
  unless "unload" is true). The runner starts in its own folder with diffusionArgs; its screen is read as frames
  (readFrames) and the newest is broadcast as lab-diffusion at most every 0.7 seconds, and at the start and the end.
  Stop ends it (asked to end, then killed after 5 seconds) and keeps what it had written. GET /api/lab/diffusion's
  now is what is writing, else the last one written.
- The runner is held as one of the Lab's programs, so the Lab going stops it; its reading threads hold the Lab
  weakly.
- Divergences, on purpose: the 8e6 cap on the kept screen output counts bytes, not UTF-16 units (Node keeps only the
  newest frame past it either way); a runner that can't start is failed at once rather than on Node's later
  'error' event (the answer is the same: started, then failed with "The diffusion runner stopped."). GET on try or
  stop falls through to Rust's own not-found answer; Node answers 404 "no".

## Bring in a full-size brain (lab_full.rs)

- POST /api/lab/full/{look,get,stop,add} is lab-fullsize.js fullSizeRoute (with lab-split.js partsOf and
  joinParts, and own-models.js inspectOwn and ownId, now models.rs inspect_own and own_id). The Lab off is 403 "The
  Computer Science Lab is off."; Look works from the phone (the path left out), the rest only here. Look reads a file
  here (inspectOwn; a brain in parts by its first part, with the parts that are missing), a link (its size from a
  one-byte Range request) or a Hugging Face card (api/models/<repo>?blobs=true, the key only to huggingface.co, no
  redirect followed): its full-size GGUF files with their sizes, a brain in parts once with the whole size. Get
  downloads the one picked (or the only one) into <models>/bob/lab/full-size through a .part, picking up a part
  left from before with a Range request when the server continues it; a brain in parts is joined with
  llama-gguf-split and its parts deleted, or kept and the first part added when the join can't happen. Add puts the
  file on Settings' ownModels (own-<name>, -2 and on when taken) with <name>.from.json beside it. Progress goes out
  as lab-full events at most every 1.5 seconds, and at the start, the join and the end.
- The download's state is held on the Lab (the download now and the last one); its thread holds the Lab weakly, so a
  Lab that goes ends it. Stop also cuts the connection, so a quiet server can't hold it.
- Divergences, on purpose: Node clears its brain's cached catalogue names after an add (lab.brain.catalogNames);
  this port doesn't touch that cache. A file name that doesn't decode (a bad % escape) is kept as it is; Node's
  decodeURIComponent throws. On Windows the free-space check is skipped (host.rs disk_free; unproven in our lab, as
  we have yet to test). A POST to another /api/lab/full/ path falls through to Rust's not-found answer, as Node's
  route also passes it on; GET on these paths does too, where Node answers 404 "no".

## Hands (hands.rs)

- GET /api/hands is hands.js handsView. The fixed lists (the Hands and their words per system, the hard limits, the
  Sort and rename tokens and samples, the connected-app presets) come from Bob's source through
  `node crates/brain/tools/rest-tables.mjs <bob>/app`, and so do hands-run.js's command rules, which Bob doesn't export: the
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
  Bob's source through `node crates/brain/tools/day-tables.mjs <bob>/app` (data/day-tables.json).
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
- POST /api/refs (refs.js add: PNG, JPEG or WebP up to 15 MB, a chat picture named by the time when it has no name, a
  name already taken gets part of the id) and GET /refs/<id>.<png|jpg|webp> are ported without a Node parity test
  (the id is random); unit test `refs::shelf_tests`. The chat brain uses the shelf as refs.js does: `describe` (the
  system prompt line), `find`, `base64_of`, `set_seen` (agent/pictures.rs, docs/handoffs/pictures-to-brain.md).
  /api/refs/update, /delete and /upright are still Node's.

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

## Bob's Lab tools since Dec 6 (lab_experts.rs, lab_merge.rs, lab_council.rs, lab_fit.rs, lab_rent.rs)

Newer than the recordings (4ac3ae6), so there are no recorded answers: read from Bob's main and tested on their own.

- lab-moe.js is lab_experts.rs, a home way of kind "experts" (`/api/lab/home/plan` and `/start`).
- The four merge ways added to Bob's mix are more `way`s in lab_merge.rs. parity.rs leaves the added ways out of the comparison.
- lab-council.js, lab-agents.js and council.mjs are lab_council.rs. On purpose: a run is a Lab run; results are saved
  after every job; code answers run in the app's code sandbox, not bare Node; the child answers with thinking off.
- moe-fit.js, moe-fit-build.js and moe-fit-worker.js are lab_fit.rs; moe-heal.js is lab_fit_heal.rs; moe-dequant.js is
  lab_watch.rs `unpack_row`, which gained IQ4_NL and IQ4_XS (checked on llama.cpp's own numbers,
  tests/golden/moe-dequant-ref.json, from Bob). On purpose: a job is a Lab run, not a queue file; Lamplight is required;
  the adapter loads with `--lora` and its strength is written into its file, because `--lora-scaled` takes FILE:SCALE in
  newer builds and splits a Windows path at its colon.
- lab-rent.js, rent-choices.js and rent-job.mjs are lab_rent.rs and lab_rent_run.rs; the GPU's own scripts are in
  brain/data/rentjob/. On purpose: the watcher is a thread, picked up again when the app opens, not a Node process; the
  GPU is told to remove itself at the limit too; one GPU type is asked for unless the user allows the others; free disk
  space is checked before a download; $10 stays free, not $20; GPUs are named `lightsmith-lab-...`.

## Running it

The window starts the front door by default (`LIGHTSMITH_CORE=0` turns it off; so does linked device access, which
needs Node on the usual port), with the groups Node has no routes for (`crates/app/src/host.rs` `RUST_GROUPS`). It starts Node on a port of its own (BOB_PORT) and bob-core on Bob's usual port in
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

### People, backups and check-ins (Dec 22)

Ported from profiles.js, user-email.js, backup.js, backup-apply.js and checkins.js: Switch user (chats, memory, keys and
the email account follow the person), removing a person whose email password an earlier version kept in the owner's
keys.json, making, reading and restoring a backup zip, the automatic backup, and check-ins on schedule and now. No 501
is left in these groups. The zip, its list and its locked keys are Bob's formats: a backup made by Bob 4ac3ae6 restored
in Lightsmith and one made by Lightsmith restored in Bob 4ac3ae6 (run by hand Dec 22). Meant differences: the file is
named "Lightsmith backup ..." and only those are ever pruned, and the card's words are Lightsmith's (cases.json ignores
them). Also ported: secret-box.js openBox's first time (`secret_box::make_box`), so a home that never ran Bob can save
keys. "Forgot it?" (/unlock/*, /api/lock/reset, /api/spares, /api/lock/spare/*) is lock_reset.rs. Handoff: docs/handoffs/people-backups-checkins.md.
