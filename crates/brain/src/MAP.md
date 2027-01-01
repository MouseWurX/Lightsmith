# crates/brain/src: code map

The Rust port of Bob's brain program. Route by route status: [../PORT.md](../PORT.md). The chat turn and agent loop:
[agent/MAP.md](agent/MAP.md). The app shell's routes (window, open, save as, help bundle, updates, removal, coding
agents): [crates/shell/MAP.md](shell/MAP.md). Routes and their groups (off by default until switched on): `lib.rs` `ROUTES`.

## The Lab (`lab*.rs`; group `lab-jobs` and the Lab read groups)

Lab changes merge when they work and a person can use them easily (AGENTS.md).

| File | What it holds |
|---|---|
| `lab.rs` | The Lab's read routes: recipe list, measures, brain scores, runs |
| `lab_view.rs` | GET /api/lab and the Playground pages that read brain files |
| `lab_pages.rs` | The step pages that only read files (/api/lab/steps, /protocol, /pipelines) |
| `lab_plans.rs` | What a job would do and what stands in its way (plan, estimate, checks) |
| `lab_writes.rs`, `lab_jobs.rs` | File-only POST jobs: recipes, Compare, the engine pick, the Forge start switch |
| `lab_run.rs` | The job runner: one Lab job at a time (POST /api/lab/start, /stop), its run in the run list, progress events, starting and stopping helper programs and servers, Peek inside's held engine |
| `lab_queue.rs` | The job queue and the check after engine updates; takes `make` and `home` jobs too (Lightsmith's, for the assistant's lab_start) |
| `lab_challenge.rs`, `lab_packs.rs`, `lab_quiz.rs` | Challenges, their packs, and the quiz every Lab brain takes |
| `lab_bench_import.rs` | Public benchmarks (GPQA Diamond, HLE text, AIME 2024, MATH-500) or a downloaded file or task folder as your own pack; POST /api/lab/benchmarks/import, GET .../sets |
| `lab_harbor.rs` | Agent benchmarks in Docker (SWE-bench Verified, Terminal-Bench 2.0 as Harbor task folders): run_task, run_harbor_pack, pack_of; Docker behind a trait |
| `lab_lineage.rs` | Run lineage (parent model, lesson sets and hashes, method, cost, the runs that made its inputs) and the lesson ledger (training/heal split, the lesson filter's counts, use in runs): GET /api/lab/lineage, Lightsmith only. Its `models` part comes from `lab_provenance.rs` |
| `lab_provenance.rs` | Model provenance (pedigree) of each model the runs started from: GGUF general.* keys or the folder's model card, the model safety check, and a Hugging Face look-up of public cards back through base models when asked (POST /api/lab/provenance/lookup, saved in `<lab>/provenance/`) |
| `lab_ladder.rs` | The Playground's size ladder (Surprise, KLD and same top word per size, against the full-size file's saved odds) |
| `lab_quality.rs` | The Lab's quality checks: drift from a reference (llama-perplexity KLD runs), the quality bar (3% / 5%, provisional until the Models spec), the held-out jobs (`<lab>/guards/held-out.jsonl`) as a 3-round benchmark with its swing |
| `lab_spec.rs` | The plug-in point for methods whose rules come from the Models project: a spec per method (`crates/brain/specs/<id>.json`, or `<lab>/specs/<id>.json` to try one), its form settings, filled arguments, the program contract (progress and step lines, a report JSON; see docs/lab-recipes.md), GET /api/lab/specs |
| `lab_dials.rs`, `lab_dials_run.rs` | Lightsmith only (group `lab-dials`): the Quality dials, to the Models spec (Bob specs/quality-dials, quick-check). `lab_dials.rs`: parts and groups by tensor name, the setting (setting.schema.json) and its hash, the cache `<lab>/dials/<sha16>/` (manifest, pieces.json, stock pieces, ref/, runs/, sweeps/), resolving a setting to pieces (`plan`), assembling a GGUF from pieces (`assemble`), cutting pieces out of a whole-model file (`cut_pieces`), the engine keys it looks for (`Eng`: LAMPLIGHT_EXPERT_SKIP, LLAMA_TABLE_KEEP/COUNT), the bar file, POST /api/lab/dials, /estimate, /name, /clear. `lab_dials_run.rs`: the jobs (fill, drift, jobs, sweep, save). Quick-check helpers (settings, wikitext-2 text, verdicts, the 12 jobs as a pack) are in `lab_quality.rs`. Handoff: [docs/handoffs/quality-dials.md](../../../docs/handoffs/quality-dials.md) |
| `lab_heal.rs` | Heal after a cut (POST /api/lab/heal/plan, /api/lab/heal): the Models recipe on a finished build job's file, then the Lab test of the healed file and drift before and after (lab_quality.rs); run kind `heal` |
| `lab_table.rs` | Train word table (POST /api/lab/wordtable/plan, /api/lab/wordtable, /api/lab/wordtable/compare): Qwen 4 word-pair table only, every other weight frozen, written into the stock GGUF; optional trace import first; held-out jobs stock against trained with the bad-tool-call rate; run kind `wordtable`; recipe `crates/brain/specs/word-table-train.json`; form mode `local` is model 1b (student GGUF taught by a teacher GGUF on this machine, recipe `crates/brain/specs/word-table-1b.json`, program `table_1b.py`). Handoff: [docs/handoffs/word-table.md](../../../docs/handoffs/word-table.md) |
| `lab_wicktrim.rs` | WickTrim (POST /api/lab/wicktrim/plan, /api/lab/wicktrim): one size budget, expert cuts and bits per part, WQH files; run kind `wicktrim` |
| `lab_peek.rs` | Peek inside: questions with the expert trace, the expert switch, the usage map's job |
| `lab_usage.rs`, `lab_cut.rs` | The usage map's reads, cut recipes, and the Lab's own cutter |
| `lab_reap.rs` | REAP scoring for the cut: lessons read by Lamplight with the expert trace and its mass (0009), scores per expert, the keep list by REAP |
| `lab_squeeze.rs` | More squeezes in Make a brain: the odd-shaped parts listed as Q2_0, and whether a llama-quantize knows a type or option |
| `lab_gguf.rs` | The Lab's GGUF reader and writer |
| `lab_steps.rs` | Free steps, the training protocol's steps and pipelines |
| `lab_home.rs`, `lab_home_run.rs`, `lab_merge.rs` | The Forge's home ways: mix, stack, take out the refusal habit, Try it first |
| `lab_experts.rs` | A home way (kind `experts`): 2 to 8 models of one kind and size become the experts of one new model with a small router; tables copied byte for byte. Handoff: [docs/handoffs/lab-newer-tools.md](../../../docs/handoffs/lab-newer-tools.md) |
| `lab_council.rs` | Teach with parents (GET /api/lab/council, POST /api/lab/council/{check,start,allow}): who may teach, the checks, the run's money limit, the graded answers as preference pairs in `<lab>/protocol/pairs/`; run kind `council`; starter jobs in `crates/brain/data/lab/council-jobs.jsonl` |
| `refusal.rs` | Answer without refusing (Bob's refusal-switch.js): the switch per model (GET `/api/refusal`, POST `/api/refusal/switch`, `/setup`, `/stop`), its calibration job (run kind `refusal-calibrate`), state in `<data>/refusal/state.json`. `load_args` and `load_fits` are read by engine/server.rs at each load; `dial_body` by its `sync_refusal` before each reply. Handoff: [docs/handoffs/game-switch-blender-refusal.md](../../../docs/handoffs/game-switch-blender-refusal.md) |
| `lab_fit.rs` | Fit a big model (GET /api/lab/fit, POST /api/lab/fit/{check,start,resume,adapter,stream}): where the experts go, the tests with rerouting off and on, the capture, each step saved in `<lab>/fit/<id>/`; the adapter slot and drive pick in `<lab>/adapters.json`, read by engine/args.rs through `launch`; run kind `fit` |
| `lab_fit_heal.rs` | Its heal, on the processor: who stood in for whom, ridge fit cut to a low rank, the check on fresh inputs, the LoRA adapter file |
| `lab_rent.rs` | Rented jobs (GET /api/lab/rent, POST /api/lab/rent/{check,start,stop,forget,pick,use,chat,mark}): the job cleaned, the checks and money rules, what the rented GPU is sent (`kit`, `pod_cmd`, `pod_body`; the scripts are in `crates/brain/data/rentjob/`), marks saved as lessons or tests |
| `lab_rent_run.rs` | A rented job from Rent to deletion: `Rents` (one at a time), `Job` (create, a lost answer looked up by name, the watch every 30 s, downloads that resume and are checked, delete tried six times, the cost in the rentals ledger), `chat`, `pick_up` (jobs still running when the app opens) |
| `forge.rs` | The Forge tab: methods, past runs, the run form's plan, the purchase card's checks |
| `forge_run.rs` | Starting and stopping a Forge run from the Lab (POST /api/lab/forge/start, /stop): `node forge/forge/forge.mjs`, its process on record in forge-live.json |
| `lab_console.rs` | The Forge console (GET/POST /api/lab/console/*): the record, commands from the model-lab folder as word lists, a model loaded here, the Chat, buttons, logs followed, STOP |
| `lab_console_relay.rs` | The console's relay on 127.0.0.1: every request and reply to the model server on the record, Hold each request, chat replies into the Chat |
| `lab_console_rent.rs` | The console's rentals: Open rental's plan (never rents), rented GPUs looked for, taken over and ended by pod id |
| `forge_ways.rs` | The four rented ways (fold experts, blend two, stitch as experts, fewer experts): ready when the Forge has the step; their plan fields and the purchase card's gate; the rental watchdog's files read back (GET /api/lab/forge/watchdog). Handoff: [docs/handoffs/forge-ways.md](../../../docs/handoffs/forge-ways.md) |
| `lab_library.rs`, `lab_export.rs`, `lab_survey.rs` | The lesson library, a set exported as a zip, the lesson builder's survey |
| `lab_write.rs` | Write lessons with a teacher (POST /api/lab/write) and lessons from my mistakes (/mistakes): the skill list, stand-in names, the teacher's streamed chat, turns run through the front desk on a stand-in home; run kind `write`. Handoff: [docs/handoffs/lab-teach-write-build.md](../../../docs/handoffs/lab-teach-write-build.md) |
| `lab_build.rs` | Build lessons from my files (POST /api/lab/build, /build/sample): ideas gathered from the survey's sources, the sample, sources.json, resumable; run kinds `build` and `sample` |
| `lab_teach.rs` | Teach a brain on this machine (POST /api/lab/teach/*): the fit rule, the trainer pack (uv, Python, libraries, converter), teach.py and fetch.py from `crates/brain/data/lab/`, fold, squeeze, Use it; run kinds `teach` and `trainer` |
| `lab_guard.rs` | Guard rails practice, Save as lesson |
| `lab_filter.rs` | Lightsmith only (group `lab-filter`): the lesson filter (checks, pass/fail counts, `filter.json`), the hand review (`<lab>/lesson-reviews/`, Clean's `--review` form), and the training guards (NEVER-TRAIN mark, held-out jobs in `<lab>/guards/held-out.jsonl`) that the Forge plan, recipes and Pairs check |
| `lab_play.rs` | The shape the Playground's and My Lab's jobs share: the checks before a job starts |
| `lab_learn.rs` | The Learn tab's experiments, Guard rails practice's sandbox turn, and Learn > Lessons' Try it, done and reset (POST /api/lab/lessons/*). Handoff: [docs/handoffs/lab-routes-rust.md](../../../docs/handoffs/lab-routes-rust.md) |
| `lab_plus.rs` | My Lab's extras (items 101 to 112, POST /api/lab/plus/*): the three switches, the blind taste test, Check the judge first, Save a chat question, Run again, Before and after Teach it, the Safety check, Share and load a recipe, Clean a lesson set (MinHash repeats). Handoff: [docs/handoffs/lab-routes-rust.md](../../../docs/handoffs/lab-routes-rust.md) |
| `lab_watch.rs` | The Playground's fNRI (POST /api/lab/watch/*): scans of which experts, heads or neuron groups light for each skill on Brain Engine, again with experts off or dials set, blocks kept for training, the weight map and change map (GGUF block readers). Handoff: [docs/handoffs/lab-routes-rust.md](../../../docs/handoffs/lab-routes-rust.md) |
| `lab_unpack.rs` | Reads weights packed at 1 to 4 bits (IQ1 to IQ3, MXFP4, Q1_0, Q2_0) for lab_watch.rs `unpack_row`, after llama.cpp's ggml-quants.c (MIT); its grids are `crates/brain/data/lab/ggml-grids.bin` |
| `lab_maps.rs` | Before and after maps (GET /api/lab/maps, POST /api/lab/maps/{make,stop,show,delete}): the original, cut and healed model compared expert by expert from the files alone, kept in `<lab>/maps/<id>/`. `Weights` reads a GGUF in one part or several (lab_watch.rs uses it too). Handoff: [docs/handoffs/lab-before-after-maps.md](../../../docs/handoffs/lab-before-after-maps.md) |
| `lab_maps_pic.rs` | Their pictures: PNG, light and dark, every panel on one colour scale |
| `lab_best.rs` | The Playground's Best answers (POST /api/lab/best/*): a bigger brain judges a smaller one's tries (or a checker marks short exact answers), the best answers and better-or-worse pairs are taught here with the Trainer pack (lab_teach.rs) or saved as a Forge plan, held-back questions asked before and after. Handoff: [docs/handoffs/lab-routes-rust.md](../../../docs/handoffs/lab-routes-rust.md) |
| `lab_library_add.rs`, `lab_hf.rs` | The lesson library's Add a set; brains and sets on Hugging Face (public cards only) |
| `lab_senses.rs` | Give it eyes / Give it ears: finding and attaching a reader |
| `lab_turbo.rs` | The Playground's MTP page and its jobs |
| `lab_context.rs` | The Playground's long-context page and its jobs |
| `lab_diffusion.rs` | The Playground's diffusion brains: try and stop |
| `lab_full.rs` | Bring in a full-size brain (split parts joined) |
| `lab_train.rs` | Lightsmith-only: training the whole model on rented cards, every expert included (the Forge plan's `train_teacher`), card sizing, every model family (`../data/train-families.json`) and which ways the Forge can train it (the Forge's `forge/train-support.json`), GET /api/lab/train-families. Handoff: [../../docs/handoffs/lab-train-every-expert.md](../../../docs/handoffs/lab-train-every-expert.md) |

Tests: `../tests/lab_filter.rs` (the filter and guards), `../tests/lab_run.rs` (Quality dials: `quality_dials_*`; My Lab's extras: `my_lab_extras, fnri_scans, best_answers`), `../tests/lab_learn.rs`, `../tests/lab_library_hf.rs`, `../tests/lab_lineage.rs` (the jobs, with fake programs that write a heartbeat so a test can see every program stopped).

## Lookup (`knowledge.rs`; group `knowledge`, and the `lookup` tool)

Lightsmith's own, not part of Bob. The model's `lookup` tool searches an installed plugin's facts with no switch (the
Star Citizen quiz: 6/100 alone, 99/100 with lookup); `knowledgeLookup` (on by default since 8 Dec 2026; `false` turns
it off) adds the library through Lightwell, Topics and older chat.

| File | What it holds |
|---|---|
| `knowledge.rs` | Plugin fact files (plugin.json `knowledge`, JSON lines), your Topics and older chat, searched with BM25; kept until a file changes; GET /api/knowledge; the tool's answer |
| `agent/tools.rs` `lookup_tool` | The tool's schema, last in the list so Bob's tools before it are unchanged |
| `agent/run_tools.rs` | Runs `lookup` (look-only); `agent/handoff.rs` marks it read-only |
| `../../core/src/plugins.rs` | The manifest's `knowledge` key (included here as `knowledge::rules`) |
| `page_html.rs`, `mathml.rs` | HTML, XHTML and CNXML as text with equations in LaTeX (the page's own, else from MathML), tables as rows, code in fences, headings as `#`; long table cells once, and a limit on one page's text |
| `page_pieces.rs` | `pieces`: text cut under its headings, never inside an equation, table, proof or code block; `rst_text`; `cut_at` |
| `pdf_layout.rs` | PDF text from where each letter sits (`agent/doc_text.rs` `pdf_drawn`): powers, indexes, tables, headings; fractions, roots, accents and lines over letters rebuilt (`build`); sums, matrices and flattened powers marked `UNREADABLE`, pictures `PICTURE`; empty-password PDFs opened with lopdf. Handoffs: [lightwell-reader.md](../../../docs/handoffs/lightwell-reader.md), [pdf-maths.md](../../../docs/handoffs/pdf-maths.md) |
| `library_get.rs` | Filling the library: readers (text, Markdown, reStructuredText, HTML, CNXML, EPUB, PDF, course zips with their PDFs, Kiwix ZIM, CODATA, PubChem elements, benchmark CSV/JSON rows), the sources the app can get (`../data/knowledge-sources.json`: subject packs, MIT OCW for Engineering), downloads with curl, background jobs; GET /api/knowledge/sources, POST .../sources/get, POST /api/knowledge/packs/folder |
| `zip.rs` `read_entry` | One file's bytes straight from a zip (EPUB pages, docs in source zips) |
| `zip.rs` `collect`, `write_zip` | Writing a zip (the chat's Files Hand, agent/files_hand.rs): files in name order, folders kept when empty, entries over 64 bytes deflated |
| `hands.rs` `post_packs`, `post_mytools`, `post_sandbox` | The Tools page's clicks on tool packs (add from a folder or .zip, switch, remove, Show code), on the Maker's tools (switch, Recently deleted, Show code) and Check the sandbox (hands-routes.js) |
| `hands_routes.rs` | The Hands page's other clicks (hands-routes.js): POST /api/hands/pwned (the first 5 characters of a password's hash, to Have I Been Pwned); POST /api/hands/settings (master switch, each Hand, hard limits, the folders ticked for chat, with pasted paths cleaned and non-folders named back), /stop (one running command, from anywhere), /undo (a file job), /recipes and /run-recipe, /mcp (add, paste a setup, switch, remove, Check; app keys locked in the box, never written plain) |
| `window_routes.rs` | Window leftovers: GET /api/look (Lightsmith's own theme colours for the cube and Quick view), GET /api/downloads (the model shop's list), POST /api/pick-folder (the computer's own folder picker) |
| `bots/` | The Telegram and Discord bots, both off by default (they send data out). `mod.rs`: `Bots`, `Host` (everything a bot needs from the app; tests pass a fake), pairing codes, `start`/`stop`. `telegram.rs`: long polling, commands, cards. `discord.rs`: the gateway, REST, requests, direct messages. `discord_mod.rs`: Keep order and the `discord_mod` tool. `room_gate.rs`: requests waiting for an answer. `socket.rs`: the WebSocket. `awake.rs`: keeps the computer awake while asked. `slur_hashes.rs`: hashed word lists. `routes.rs`: /api/telegram, /api/discord, /api/rooms/discord. Handoff: [docs/handoffs/telegram-discord-accounts.md](../../../docs/handoffs/telegram-discord-accounts.md) |
| `email_send.rs` | One test email from the account to itself (email-send.js): SMTP with TLS on 465 or STARTTLS on 587; `rooms.rs` `post_email_account` saves and tests the account |
| `wake_task.rs` | Run schedules when closed: the Windows Task Scheduler task (`set`) and whether a schedule is due (`due`, read by `bob-core --wake`) |
| `n8n_import.rs` | An n8n workflow turned into a routine and a report (n8n-import.js); `routines.rs` saves it, switched off |
| `page_watch.rs` | Watch web pages (page-watch.js): the list in page-watches.json, one look at a page, the watch_page tool, the look every 5 minutes; the routine start "Web page changes" uses the same look |
| `routine_run.rs` | Runs routines (routine-run.js): the once-a-minute look at what starts each one (time, folder, email, web page), each step, its tools with the step's fields under the names the tools read, "Ask the brain" on Lamplight or Ollama |
| `more_tools.rs` | Settings' More tools (more-tools-routes.js, more-tools.js): GET and POST /api/more-tools; the switches, email account details, calendars, web services, page watches and what is ready here; the password, private calendar link and service keys go to the locked store through `Brain::save_key`. testCalendar reads one now |
| `recycle.rs` `recycle_with` | Throwing things away without a Brain (the Files Hand): the computer and the way to PowerShell passed in |
| `media_tags.rs` | Tags and names of music, video and photo files (media-tags.js): ID3, FLAC, Ogg and MP4 tags, the date a photo was taken, episode and film names; the chat's Sort and rename Hand (agent/sort_hand.rs) |
| `data/win-offline.cs` | Bob's Windows sandbox program (an AppContainer with no network, credited in the commit; `--box`, `--memory-gb` and `forget` are Lightsmith's, for job_box.rs), built with the C# compiler that comes with Windows the first time a command runs offline (agent/hands_run.rs) |
| `harness_routes.rs` | Group "harness" (slice 10): /api/harness (switches, clear undo, weekly, chat places, crash reports), /api/crash (reports, Safe start), /api/quiet, /api/guest; the run marker (running.json) at start and stop. Handoff: [../../docs/handoffs/harness-computer-routes.md](../../../docs/handoffs/harness-computer-routes.md) |
| `health.rs` | Group "harness": GET and POST /api/health, the Health panel (engine, model, graphics memory, disk, Mesh devices, last errors, crash reports) and its two fixes (load the chat model, unload models). Handoff: [../../docs/handoffs/rust-only.md](../../../docs/handoffs/rust-only.md) |
| `computer_routes.rs` | Groups "everyday-writes" and "backup-writes" (slice 10): spending sheet line removal, tray dot, focus timer, the People and Switch user routes, check-ins settings and Check now. The work is in the three below. |
| `lock_reset.rs` | A forgotten passcode: the spare key another device keeps (`offer`, `pickup`, `give`), one-time codes by email or Discord (`send_code`, `use_code`), the encrypted files set aside (`set_aside`), the spares kept here for other devices, and the lock screen's calls (`at_the_door`) |
| `people.rs` | Who is in (one per home, in memory), their folder and files (`own_dir`, `sessions_dir`, `overlay` over the settings), add, rename, remove, passcodes, `switch`, `unlock`, and `door`: what the passcode lock and the people let through, asked by bob-core before every route. Code that reads chats, memory or keys gets its folder here, never from dataDir directly. |
| `backup.rs` | Backups: what goes in (`PARTS`, `NOT_BACKED_UP`), `make`, `read`, `stage` (a restore waits), `apply_waiting` (it goes in at the next start), the automatic one (`tick`, `start_timer`) and the /api/backup routes. |
| `checkins.rs` | Check-ins: the built-in checks, your own lines through the small model, what was told before, `run` and the minute look. |
| `schedules.rs` `Schedules` | The Schedules Hand's list (schedules.json): add, change, remove, what is due, marking a run; the clock is everyday.rs's |
| `data/office-uno.py` | Bob's LibreOffice helper (credited in the commit; Excel-style formulas, sheets made first and readable dates are Lightsmith's), built into the chat's Office Hand (agent/office_hand.rs) and written beside the office profile when a job runs |
| `data/blender/smooth_blend.py`, `data/blender/lightsmith_blender_link.py` | Lightsmith's own Blender kit (smooth blend, save a GLB) and add-on (127.0.0.1:9878, secret in the address, this computer only), written out by agent/blender.rs |
| `data/pdf-glyphs.json` | PDF glyph names to letters (agent/pdf_glyphs.rs) |
| `data/bob-apps.ps1`, `data/bob-apps-mac.js`, `data/bob-apps-linux.py` | Bob's Apps Hand helpers (Windows UI Automation, macOS Accessibility, Linux AT-SPI; the same files with Lightsmith's words on the red bar and Lightsmith's window blocked too), built into the chat's Open and use apps Hand (agent/apps_hand.rs) and written to the data folder's `helpers` when the Hand first starts one |
| `painter_run.rs` | One picture or clip from stable-diffusion.cpp: sd-server through its native API (img_gen, vid_gen, the job poll, cancel, the file saved), sd-cli as the fallback (painter.js paint), progress and Stop; `paint` is the front door the chat's make_image and make_video use (agent/making.rs). Handoff: [../../docs/handoffs/making-tools.md](../../../docs/handoffs/making-tools.md) |
| `data/bob-audio.py` | Bob's sound-effect helper (AudioLDM 2; the same file, credited in the commit), written to the audio workshop when make_sound runs |
| `facts_import.rs` | Facts packs made outside the app (Bob's digest, `../tools/knowledge-bases/`): a pack folder with facts.jsonl and pack.json but no index, whatever its id, is indexed when Lightwell next syncs, and again when a newer facts.jsonl is put over it. Handoff: [knowledge-bases.md](../../../docs/handoffs/knowledge-bases.md) |
| `../tools/knowledge-bases/` | Not in the app: `fetch.py` downloads what `sources.txt` lists (20 seconds apart, refusals never retried), `knowledge_bases.py` turns UniProt Swiss-Prot, MeSH, ChEBI and USDA FoodData Central into facts packs with no model, `test_knowledge_bases.py` checks it on small made-up files |
| `../examples/lookup_trial.rs` | Not in the app, a thin command line over `trial.rs`: the chat loop on a real llama-server with the web, date and Lightwell entries from a file, or the web from a program on this computer (`--web`), nothing on the internet; for scoring looked-up pages. [lookup-trial.md](../../../docs/lookup-trial.md) |
| `../examples/think-back/` | Not in the app: six multi-step jobs and the on and off settings for comparing Qwen 4 with and without its earlier reasoning (Models handoff 202), run through `lookup_trial`. [think-back-trial.md](../../../docs/think-back-trial.md) |
| `coding_jobs.rs`, `../examples/coding_jobs.rs` | A list of coding jobs run with nobody watching, for tests, not in the app: each in a new folder with the file tools and run_command, no time limit, folder and whole chat kept (`Run`, `work`). [coding-jobs.md](../../../docs/coding-jobs.md) |
| `job_box.rs` | The box such a job runs in: its tools kept to one folder (`JobBox::refuses`, asked in agent/live.rs `tool_now`), every command in a sandbox of the run's own (`Sandbox`, `wrap`; AppContainer on Windows, bubblewrap on Linux), and `check`, which proves it holds before the first job. `Machine::job_box` carries it; None everywhere else |
| `trial.rs` | One question through the chat loop on a real llama-server, sealed off (`Door`, `run`), and how its answer is marked (`Check`, `right`); used by lookup_trial and the self-improvement run |
| `../tools/rattle/`, `../examples/library_pack.rs` | Not in the app: `rattle_pack.py` turns a checkout of Rattle (Anthropic's proof language) into pack lines with programs, proofs and tables whole, `test_rattle_pack.py` checks its cuts; the example builds any pack from lines and prints what a lookup gives a model. Handoff: [rattle-pack.md](../../../docs/handoffs/rattle-pack.md) |
| `library_embed.rs` | Search by meaning: an `Embedder` trait (Lamplight's /v1/embeddings in the app, started by `engine::Engines::start_embed` on the processor; `Live` takes turns on that one server), builds that carry on after a stop and leave out refused pieces, a pack's vectors in `<pack>/meaning/` (signed bytes, length 1), nearest pieces, reciprocal rank fusion with keyword search (`search`, what every lookup calls), `knowledgeEmbedModel` (blank is off); POST /api/knowledge/packs/meaning |
| `fact_keys.rs` | Comparing facts without damaging them: `json_line` (a reply line with single-backslash LaTeX), `not_in` (formulas, signs, C++/Na+ and units a passage doesn't hold), `squash`, `name_key`, `value_key` (what Sort and disagreements compare) |
| `library_facts.rs` | Structured facts from a pack: a brain reads each passage and writes thing, property, value, unit entries with their source; disagreements are kept and flagged; output is the `<pack>-facts` pack plus `facts.jsonl` and `conflicts.jsonl`, then Lightwell syncs. Each entry has `scope` (when it holds) and `quality` (its passage's score); damaged passages are skipped (`passage_quality`) and a whole run must pass `facts_fidelity` first. POST /api/knowledge/packs/facts runs it on the rented serverless endpoint (`serverless::job_target`), or with `here` on a brain on this computer (`model`, blank = main brain; `brains_here` lists them) in a Lab server (`lab_run::start_server`) with `slots` passages at once (`extract_parallel`, default 4, at most 8), thinking off, a 200-passage trial (into its own `<id>-trial-facts`) or all; a whole run keeps `<library>/<id>-facts.progress.jsonl` and resumes from it where the text is still the same. POST /api/knowledge/packs/facts/stop stops a run here. POST /api/knowledge/digest (Library: Digest into knowledge) reads a folder into a pack once, then pulls out every passage's facts, resumable |
| `passage_quality.rs` | Passage quality, Bob's checks (PR 493): `garbled_text`, `stripped_math`, `orphan_fragment`, `superscript_soup`, combined in `passage_quality` (0 to 1). The score rides on each fact (`quality`) into Lightwell; under 0.7 (`LOW_QUALITY`) a fact shows as low confidence |
| `facts_fidelity.rs` | Golden fidelity check: the brain reads `golden_facts.jsonl` (10 passages, 23 known facts) and must score 90% (found / (expected + wrong)) before a whole-pack run here; a resumed run skips it |
| `lightwell.rs` | Lightwell, the knowledge database: one SQLite file `<library>/lightwell.db` rebuilt from each pack's facts.jsonl when it changes (`sync`). `about_message` is what the app looks up itself for each message (`knowledge::given` makes the note, `agent/live.rs` puts it in the turn note). Facts with their scope, quality and topic-tree path (pack > source folders and titles, five levels); installed plugins' knowledge files become rows too (`plugin_entries`, packs `plugin-<id>`). Links table (`relink`, rebuilt when any pack or its `links.jsonl` changes; in the background, `relink_beside`, when only `LINKS_VERSION` did): a value that is another thing's name, a value that mentions one, and a pack's own `links.jsonl`; a link wakes only while both ends' packs are installed and on (`links_of`, `link_counts`). `facts_for`: exact hits that match the question, then facts word and meaning search found (small numbers don't count; symbols are also read as words, `symbol_words`), then links (1 hop, 2 at most, each must match the question), then the named things' other facts, at most 8 lines; `search` serves those before passages and is what every lookup calls. GET /api/knowledge/lightwell[?thing=]: packs, links, cross-pack and tree-node links, tree, one thing's facts and links. Handoff: [lightwell-lookup.md](../../../docs/handoffs/lightwell-lookup.md) |
| `lightwell_browse.rs` | The model going through Lightwell by hand: the actions of the `lookup` tool (`run`: map, browse, search, open, related), what a lookup by words says when nothing fits (`nothing`), the links at the end of one that found something (`on_from`) and of an item's first page, where the model has been this turn and what a long walk is reminded of (`Trail`, held by `agent/live.rs`, handed to `agent/run_tools.rs` in `Ctx`), the map beside each message (`note`), packs under their subjects (`Shelf`), the kinds of link of a thing with many, and old replies shrunk to a line (`shrink`, called by `agent/flow.rs`). Reply format shared with Bob. Handoff: [lightwell-browse.md](../../../docs/handoffs/lightwell-browse.md) |
| `lightwell_tree.rs` | Lightwell's tree of branches and items, `<library>/lightwell-tree.db`: built beside the program from each pack's `tree.jsonl`, or from the places its facts or titles carry (`ready`), what a path leads to (`Tree::find`), and the subjects above the packs (`Tree::shelves`, `Tree::shelf`) |
| `lightwell_sort.rs` | Sort into knowledge (Lab): a facts pack (any `<library>/<id>-facts/facts.jsonl`, Bob's packs too) or a folder of loose facts; duplicates merged keeping every source; a brain on this computer files each thing into the topic tree 20 at a time (reusing Lightwell's nodes, thinking off); conflicts flagged; output `<name>-facts` with each fact's `path`, `report.json`; resumable (`<id>.sort-progress.jsonl`), Pause/Resume/Stop. GET/POST /api/lab/sort, POST /api/lab/sort/control |
| `library.rs` | The knowledge library: packs in `<home>/knowledge/<id>/` (pack.json plus a tantivy index on disk), built from fact files with a swap-in, searched across the packs that are on, passages with the very code name or version asked about first (`Whole`); `knowledgePacks` ticks one off; GET /api/knowledge/packs, POST .../import, .../switch, .../remove |
| `looked_up.rs` | Remember what it looks up (`rememberLookups`): after an answer from the web, the passage it rests on is saved to the `looked-up` pack with its address, date, status and check-again date; `for_message` (what is kept on each message, for `knowledge::given`), `find`, `section` (last in a lookup, marked as outside text), `instead_of_web`, `beside_web`, `offline`, `after_answer`; GET /api/knowledge/looked-up, POST .../delete. `library.rs` `change` and `library_embed.rs` `follow` change single pieces with no rebuild. Handoff: [looked-up.md](../../../docs/handoffs/looked-up.md) |

The switch is Settings > Tools, Look up knowledge (`knowledgeLookup`, `knowledge::SWITCH`), kept in `config.rs`
`LIGHTSMITH_KEYS` with `knowledgePacks`. Handoffs: [docs/handoffs/knowledge-star-citizen.md](../../../docs/handoffs/knowledge-star-citizen.md),
[docs/handoffs/knowledge-library.md](../../../docs/handoffs/knowledge-library.md).

## Serverless cloud GPUs (`serverless.rs`; group `serverless`)

Lightsmith's own, not part of Bob: a big open model on a RunPod serverless (load balancing) endpoint with Lamplight
as the server. Off by default twice over: the route group is off, and the RunPod (serverless) service must be on with
its privacy card and key. Nothing here creates or rents anything on RunPod.

| File | What it holds |
|---|---|
| `serverless.rs` | The endpoint's address from the rental's `endpointId`; health (`/ping`: ready, loading, starting, refused); `wake` (asks until ready or the time limit); the month's limit check; the cost line and estimate; ledger rows (`rentals-ledger.json`, marked as estimates); `current` (the endpoint in the Rented brain slot, for the chat path); making an endpoint on RunPod (`plan_of`, `pool_for`, `create_body`, `made`, API v2 through `Fetch::send_web`); a cached Hugging Face model (`hf_repo`, `model_reference`, `cached_dir`, `save_input`, `attach_model`, RunPod GraphQL `saveEndpoint`); GET /api/serverless, POST /api/serverless/wake, /status, /create |
| `rent.rs` | The rental list it reads (service `runpod-serverless`); keeps `storagePerMonth`, `idleSeconds` and RunPod's own `address` when set; `add_made`, `*_pub` helpers for serverless.rs |
| `rental_run.rs` | Jobs on what is hired (rental.js Rentals.chat, Machines): `Rentals` (approval, the Hire it card, limits, one machine per rental, stopped 30 s after its last job, machines left running, Stop), `Service` (RunPod, Vast.ai and Lambda: start, look, stop, list; a lost create answer looked up by its unique name), `server_command` (the machine's own time limit and key), `prompt_line`. Every call goes through `Fetch::send_web`, the key on curl's standard input. Used by agent/live.rs (`rent_remote`, `offer_rent`, `answer_rent`). Handoff: [docs/handoffs/lab-rentals.md](../../../docs/handoffs/lab-rentals.md) |

Doc: [docs/serverless-runpod.md](../../../docs/serverless-runpod.md). Handoff:
[docs/handoffs/serverless-runpod.md](../../../docs/handoffs/serverless-runpod.md).

## Cloud brains (`cloud_brains.rs`, `agent/remote.rs`)

A cloud model as the chat brain, off by default (`cloudBrains`). Handoff:
[../../docs/handoffs/cloud-brains.md](../../../docs/handoffs/cloud-brains.md).

| File | What it holds |
|---|---|
| `cloud_brains.rs` | The services (fixed addresses, key names, where the data goes) and brains (`SERVICES`, `BRAINS`), GET /api/cloud-brains (`list`), POST /api/cloud-brains/use (`use_brain`), the turn's where-it-goes line (`where_line`), the privacy card (`privacy_card`), what the turn needs to reach one (`remote`) |
| `agent/remote.rs` | One streamed reply from a server elsewhere: the body fitted per service (`adapt`, `Style`), thinking read from the built request (`thinking_of`), the request through `outside::Fetch::send_web` with the key on curl's standard input (`chat`) |
| `config.rs` `LIGHTSMITH_KEYS` | Settings only Lightsmith has (Bob's generated tables don't list them) |
| `settings_write.rs` `privacy_gate` | The Cloud brains privacy card before the switch turns on |
| `agent/live.rs` `Live::reply`, `Live::cloud_remote` | A cloud brain skips loading and goes through remote.rs; its failures are said plainly |

## Chat heads (`chat_heads.rs`, `agent/anthropic.rs`, `agent/responses.rs`)

Claude, OpenAI and Gemini on the user's own key, each in its own chat; off by default (costs money, sends the chat out).
Handoff: [../../docs/handoffs/chat-heads.md](../../../docs/handoffs/chat-heads.md).

| File | What it holds |
|---|---|
| `chat_heads.rs` | The companies and heads (`SERVICES`, `HEADS`), a head's turn settings (`head_cfg`), list prices and `cost`, monthly limits (`headLimits`), `send` (limit checked, cost held then settled in rentals-ledger.json), `ask` for the ask_head tool, keys and key files (`cloudKeyFiles`, read again at each start), the GitHub token, heads for the newest own chats, GET and POST /api/chat-heads, the privacy card |
| `agent/anthropic.rs` | Claude's own Messages API: the request (`request`, prompt cache marks) and its stream (`Reader`) |
| `agent/responses.rs` | OpenAI's Responses API: the request and its stream |
| `agent/remote.rs` `Style::Anthropic`, `Style::Responses`, `google_line` | Which form a service speaks; Gemini's thoughts kept out of the answer |
| `agent/live.rs` `head_send`, `ask_head`, `busy_sessions` | A head's job loads nothing here; the talk an ask leaves in the head's own chat |

## Work on repositories (`code_copy.rs`)

| File | What it holds |
|---|---|
| `code_copy.rs` | POST /api/self-work/copy: Make the code copy (git clone into inn/own-code/<id>, the copy's own commit name, the branch it started on). Uses the computer's Git; says how to get it when there is none. The job itself: agent/repo_work.rs and agent/flow.rs `repo_job`. Handoff [../../docs/handoffs/maker-repo-off-node.md](../../../docs/handoffs/maker-repo-off-node.md) |

## Skills (`skills.rs`, `../skills/`)

Lightsmith's own, not part of Bob. Off by default: nothing loads until settings.json has `"skills": true` (Settings,
Tools, "Skills"). Short how-to-work guides, no facts.

| Where | What |
|---|---|
| `../skills/*.md` | The built-in skills, one per job and one per topic; [../skills/MAP.md](../skills/MAP.md) lists them and the file format |
| `skills.rs` | Reading skills (built-in, then `<home>/skills/*.md`), the switch, the job notes, the `use_skill` tool and its answer, `/name` |
| `skill_versions.rs` | Every installed text of a skill, `<home>/skills/versions/<name>.json`: install, go back, hand edits kept |
| `improve.rs` | Self-improvement, the app's side: the stack, the hours a run needs, the record's keys, scheduling into the job queue, the `/api/improve` routes, putting clear wins in use (`go_live`). [Handoff](../../../docs/handoffs/self-improvement.md) |
| `improve_run.rs` | The run itself (`bob-core --improve`): answers several questions at once, checks the test itself, takes the worst weak point, edits its skill, tests it, keeps, retests or drops it, looks back after 3 kept, leaves what it found for the app to put in use. `load` starts the model as the chat does (`engine/server.rs` `Engine::trial`) with as many questions at once as fit |
| `improve_rules.rs` | The rules for keeping a change (`Rules`, rules.json version 4), the step-by-step hidden test (`steps`, `judge`), its luck and 95% range, the tiers, `trend` |
| `improve_needs.rs` | The fix most likely to help a change that won but hurt another kind (`predict`, from fixes.json) |
| `improve_history.rs` | The model's history: a notice for each change that went live or was taken back (`add`, `view` with its undo, `tell` to an open window) |
| `improve_lora.rs` | The trained add-on (one LoRA) that Models' checkpoints/active.json names: checked and put in use at a new chat (`renew`), loaded by the engine (`file`, through `lab_fit::launch`), one step back (`post_lora`) |
| `improve_lessons.rs` | The lessons a run makes for weak points no edit fixed: which reply may be one (`fault`), the queue, its copy in the Lab's lesson sets (`publish`) |
| `agent/flow.rs` | The chat's skill in the turn note, `/name` as a hidden note, the reviewer's skill at the end of its job |
| `agent/tools.rs` | `use_skill` last in the tool list; `schema_for` knows Lightsmith's own tools (`lookup`, `use_skill`) for the call check |
| `agent/run_tools.rs`, `agent/handoff.rs` | Runs `use_skill` (look-only, read-only) |
| `hk_brain.rs`, `routine_run.rs` | Housekeeping's and a routine "Ask the brain" step's skill |
| `config.rs` `LIGHTSMITH_KEYS`, `settings.rs`, `settings_write.rs` | The switch |

Handoff: [docs/handoffs/skills.md](../../../docs/handoffs/skills.md).

## No data out (`no_data_out.rs`)

The owner's rule (Dec 7, 2026): nothing Lightsmith ships or starts may send usage data. Always on, no setting.

| Where | What |
|---|---|
| `no_data_out.rs` `SWITCHES` | Every tool's off-switch environment key, from Bob's phone-home scan; `FILE_SWITCHES` and `NO_SWITCH` list the rest |
| `lib.rs` `close`, `stop_servers` | Closing the app: rentals, every engine and the voices stop side by side, then the background work. Handoff: [docs/handoffs/quit-fully.md](../../../docs/handoffs/quit-fully.md) |
| `job_object.rs` | Windows: ties the engine, kept helpers and the browser to the brain's process, so none outlives it |
| `runner.rs` `command` | Sets the switches on every program started through `Outside` (uv, Python, voice, painter, office) |
| `lab_run.rs` `command`, `lab_challenge.rs` `run_tool_lines` | The same for the Lab's programs  |
| `lab_survey.rs` `office_job` | Writes LibreOffice's profile settings (update check, crash reports, usage collection off) first |
| `hands.rs` `mcp_presets` | MCP presets without the third-party Blender add-on |
| `../../app/src/host.rs` | Sets the switches on Bob's brain program and bob-core (shares `no_data_out.rs` by path) |

Not touched: the engine launcher (Lamplight sends nothing). Tests: `no_data_out.rs` unit tests,
`../tests/no_data_out.rs` (every started program gets the switches; `--ignored`: network recording with real tools).
Handoff: [docs/handoffs/no-data-out.md](../../../docs/handoffs/no-data-out.md).

## Engine install and pin

| File | What it holds |
|---|---|
| `data/engine-releases.json` (made by `tools/engine-releases.mjs`) | Where each engine is fetched from. Lamplight (`brainengine`): repo `MouseWurX/Lamplight`, tag and checksums in `brainEnginePin` (Lightsmith's own pin since Dec 7 2026, kept by the generator). |
| `releases.rs` | `brain_engine_pin`, `engine_for`, `find_release`: the release and file for this computer. |
| `engine_install.rs` | `install_overlay`: Lamplight's files on top of llama.cpp's tested build (b12359); `base_of` picks the CUDA build they need. |
| `engine_keeper.rs` | Updates an installed Lamplight that isn't the pinned one. |
| `engine/args.rs` `be_number`, `settings.rs` `brain_engine_number` | Lamplight's release number from `lamplight-<n>b<base>` (and the older `brain-engine-<n>b<base>`). |
| `engine/args.rs` `vulkan_build`, `VULKAN_MARGIN_KEY` | Vulkan builds get `LLAMA_GUPPI_MARGIN_MIB=2048` until Lamplight 52 sets it itself. |
| `engine/extras.rs` `spec_gate_env`, `repeat_guesser` | The low-acceptance gate for guessed words (`LLAMA_SPEC_GATE=0.3`); left out for Qwen 4 with MTP from Lamplight 59, whose repeat guesser it would pause. |
| `engine/args.rs` `engine_plans_all`, `size_picked`; `engine/extras.rs` `PLANS_ALL_FROM_BE`; `engine/server.rs` `sized_otherwise` | From Lamplight 60 the engine picks every setting nobody chose, so only chosen ones are passed. Handoff docs/handoffs/engine-plans-all.md. |
| `engine/args.rs` `gemma4_fault`, `GEMMA4_KEY` | Gemma 4 on a CUDA Lamplight 55 gets `LLAMA_KQ_MASK_POS=0`; 56 has the fix. |
| `engine/extras.rs` `GUPPI_FROM_BE`, `mtp_slower`; `engine/server.rs` `sizes_itself`, `guppi_ctx` | From Lamplight 51 the engine plans its own memory: the launcher's Conductor is no longer the default, the real context size is read back after a load, and another size is no reason to load again. NemoChonk's MTP stays off unless asked for. |
| `engine/args.rs` `resolve`, `shown_name` | A model's files: its `llamacpp.models` entry, else the list of models you added (`ownModels`), else Ollama's folder. `shown_name` gives the name on that list for anything a person reads. Handoff docs/handoffs/added-model-names.md |
| `engine/parts.rs`; `engine/args.rs` `place_split`; `engine/extras.rs` `GUPPI_PART1_TO_BE` | The files of one model: the parts of a split one, the lookup table in its own file (`--ple`, DeepSeek V4.1's Engram table), the bytes held in memory. A split model with its weights past part 1 is placed by the launcher up to Lamplight 56. Handoff docs/handoffs/split-models.md |
| `engine/apu_fit.rs`; `engine/args.rs` `apu_place`, `apu_need`, `hand_placed`; `engine/server.rs` `apu_step_down` | Built-in graphics (`sharedGraphics`, the Legion Go), Bob's apu-fit.js: the brain wholly on the graphics, split, or on the processor by the memory free now; after running out of memory, half the graphics, then the processor, then half the chat memory, kept in `engine-care.json` `apuFit`. The Conductor reads at most step 2048 there, with no fill. Handoff docs/handoffs/turn-setup-refusals.md |

## Models and engine leftovers (slice 12)

| Where | What |
|---|---|
| `catalog_pages.rs` | Find more models (POST /api/catalog-find: Hugging Face or ModelScope search) and Add a model page (POST /api/catalog-added/look, /add: a page's .gguf files, one per quantization, pinned to its commit with size and sha256, saved in settings catalogAdded) |
| `own_models.rs` | Models of your own: POST /api/own-models/pick (the system's file picker through `Outside`), /inspect, /api/own-models (add), /remove (the file is never touched; jobs using it are emptied) |
| `shop.rs` `hf_token`, `with_hf_key`, `dest` | Gated models download with the saved HF_TOKEN, sent to huggingface.co only; ACE-Step's checkpoints go into its own folder; a model with no files says it comes only through Ollama |
| `engine/hot.rs` | Hot experts on the card: `hot_args` (--moe-cache-mib, the cache share, -lv 4, the profile's ranking in LLAMA_MOE_CACHE_RANKING), the logbook lines, the engine's own words after a load |
| `engine/step_fit.rs` | GUPPI fits his working memory to the card: the engine's buffer lines, the smaller step plan, the steps kept in engine-care<tag>.json; `engine/server.rs` `start` loads again at the smaller step after running out of card memory, and switches in place after a short load (POST /context) |
| `engine/server.rs` `beside_place`, `read_card_now` | The second brain goes on the graphics card when the card isn't busy and has room (nvidia-smi), else the processor |

Tests: unit tests in each file, `../tests/engine_leftovers.rs`, `../tests/downloads.rs`. Handoff:
[docs/handoffs/models-engine-leftovers.md](../../../docs/handoffs/models-engine-leftovers.md).

## Downloads and setup

| Where | What |
|---|---|
| `model_find.rs` | Models already on the drives: POST /api/models/find-on-drives (`post`, `look`), the search (`drive_roots`, `ask_everything` on Windows with Everything's es.exe, `walk_drives` otherwise), hard or symbolic links into the models folder's found/ (`link_files`), a catalogue model's missing part found under another name by its checksum (`link_missing_parts`), what was found (`read_links`, `summary`), the first look after the first start (`first_look`), and an installed Lamplight in another home copied into this one (`adopt_engine`) |
| `models.rs` `start`, `rescan`, `freshen` | Start-up work of group "model-writes": waiting downloads carry on, the model folders are scanned, the first look at the drives, the daily model list check (`catalog.rs` `due`); GET /api/models scans again in the background when the scan is over ten minutes old |
| `shop.rs` `describe`, `download` | Every refusal is a sentence (409), also for an entry with `notYet` |

Handoff: [docs/handoffs/downloads-setup.md](../../../docs/handoffs/downloads-setup.md).

## Home folder at start-up (`home_find.rs`)

| File | What it holds |
|---|---|
| `home_find.rs` | Where Lightsmith's home folder is: home.json beside the program or Lightsmith's own pointer (`own_pointer`, appData/Lightsmith), a home above the program, BOB_AGENT_DIR. Lightsmith's port (`PORT` 7787, never Bob's `BOB_PORT` 7777). Bob's pointer and config are only read (`bob_home`, `bob_model_roots`) to find his models; Bob's home can't be chosen. Which home.json to write, why a folder can't be a home, the first-run question's words, a new home's config.json. Used by bob-core `--window` (crates/core/src/starter.rs: `free_or_spare`, `side_by_side`). |

## Instant file search (`file_index/`; route `GET /api/core/find-files`, always on)

Lightsmith's own (Bob had none), on by default (config.json `fileSearch` false switches it off). Details: [file_index/MAP.md](file_index/MAP.md).

| File | What it holds |
|---|---|
| `file_index/mod.rs` | The settings (`plan`), the background thread (`Service`, `shared`, `start_if_on`), the route (`get_route`) and the find_files tool (`tool`, `tool_on`) |
| `file_index/index.rs`, `fuzzy.rs` | The index and its search: fuzzy match, typos, ranking |
| `file_index/walk.rs`, `store.rs` | Walking the folders (only changed ones after the first walk) and the copy kept on disk |

## Safety: Quarantine, Lock my chats and memory, secrets (`safety_routes.rs`, `vault.rs`, `agent/quarantine.rs`)

| Where | What |
|---|---|
| `vault.rs` | vault.js: the per-home data key, files scrambled with AES-256-GCM (Bob's BOBVAULT1 header), read, write and append that keep a locked file locked and save a new chat or memory file locked while the lock is on, switching every chat and the memory file over, the passcode-wrapped key |
| `secret_box.rs` `save_key` (and `Brain::save_key`) | The one writer for a key kept locked in keys.json (passwords, private links, service keys from any settings page); read back with `saved_key` |
| `safety_routes.rs` | POST /api/quarantine/settings, /api/quarantine/release, POST /api/lock (the switches, passcode change, encryption on and off), /api/lock/now, GET and POST /api/secrets (add and remove a key, sealed in the box when Lock secrets is on), POST /api/private-web |
| `phone.rs` | Group "safety": GET and POST /api/phone-access (Pair a phone: the "remote" keys, a new passcode shown once), POST /api/phone-access/firewall (the Windows rule as administrator; the Linux line to run); `door_conf` for bob-core's door (crates/core/src/door.rs). |
| `agent/quarantine.rs` | quarantine.js: the watch over one job (a second try after a no, the same failing step, limits pushed, claims with no tool behind them, racing while working without asking, the review's Quarantine line), the card, the refusal for every action while quarantined, release |
| `agent/run_tools.rs` | The secrets hard limit (off lets the assistant read secret-looking files, never its own keys), remember and forget through the vault |

Handoff: [docs/handoffs/rust-safety.md](../../../docs/handoffs/rust-safety.md).

## Reminders, memory and notes (`reminders.rs`, `saving.rs`, `housekeeping.rs`, `agent/notes.rs`, `agent/recall.rs`)

| Where | What |
|---|---|
| `reminders.rs` | The reminder timer (every 15 s, started in `lib.rs` `desk()`): due reminders become a `reminder` event (title, time, repeat, urgent, quiet), repeating ones move on to their next time (`next_repeat`: daily, weekdays, weekly, monthly, yearly), all under the one-writer lock so two brain programs never pop the same reminder |
| `saving.rs` `one_writer` | The lock Bob's saving.js uses (`<file>.lock`, "pid ms", taken over when stale or its program is gone) |
| `agent/run_tools.rs` | The `reminders` tool (repeats, urgent), `remember` (forget, keep until a day), `list_folder` (sort by newest or biggest), quick notes on `notice_board` |
| `agent/notes.rs` | Quick notes and Auto notes (notes.js): note, find, take away, the notes that fit a message |
| `agent/recall.rs` | What each message carries: pinned messages, memories that fit (per project when Per-project memories is on), Auto notes, and expired memories left out |
| `hk_brain.rs` | Tidy up now, the five-minute round and Sum up and carry on: summaries, topics by name and by meaning, vectors for topics, memory lines and how-tos, the document index and its watch, the Sunday digest; locked files through `vault.rs`. Handoff: [docs/handoffs/tidy-and-chat-actions.md](../../../docs/handoffs/tidy-and-chat-actions.md) |
| `housekeeping.rs` `drop_expired_memories`, `hk_brain.rs` | Expiring memories: lines past their day leave the memory file on the idle tick, after a backup |

The window side: `../../core/src/relay.rs` (Node's reminders while the Rust agent answers /api/events), `../../app/src/main.rs` `reminder` (the pop-up), `../../pages/chat/src/model.rs` (the note in the chat). Handoff: [docs/handoffs/reminders-memory-folders.md](../../../docs/handoffs/reminders-memory-folders.md).

## Mesh (`mesh.rs`, `mesh_link.rs`, `mesh_links.rs`, `mesh_files.rs`; group `mesh`)

| File | What it holds |
|---|---|
| `mesh_pair/` | Pairing (bob-net-pair.js): the sealed handshake (X25519, HKDF-SHA256, AES-256-GCM, the four-digit number), the door side /api/pair/hello, ask, status and finish, and Find devices, Pair, the Yes or No answer and the Tailscale list for this computer. `Here` is everything it reads or writes on this computer, `Knock` the network: tests pass fakes for both |
| `mesh_lend.rs` | Lend and borrow a brain (share-brains.js): GET /api/lend/hello, POST /api/lend/chat (the Quick brain, streamed as events), `Lenders` (each device's last hello, pick, chat, strikes), `hello(b, address, force)` for the job and card parts, and `BrainBorrow`, the desk's way to ask other devices (agent/live.rs `Borrow`) |
| `mesh.rs` | Settings, Devices: GET and POST /api/share-brains (the view never holds a passcode; a new passcode is locked before it is written), the link log, who a chat can be sent to, pairings and a lent card's powers (none while Node's memory isn't Rust's). Address rules (Tailscale, this home network), the task pick. Pairing and lending are in `mesh_pair/` and `mesh_lend.rs` |
| `mesh_card.rs` | Share a graphics card (share-card.js): `Lender` (POST /api/lend/card: who may have this card, how much room, giving it back for a game), `Borrower` (asks the other devices for theirs before a model loads, keeps them, notices one taken back). `LendHost` and `BorrowHost` are what each side reads of the computer: tests pass fakes. GET /api/lend/powers |
| `mesh_gate.rs`, `mesh_log.rs`, `card_use.rs` | The gate in front of the card server that lets only the asking device in; the link log's notes; how much of the graphics card is free |
| `mesh_seal.rs` | The keys two paired devices share, for sealing the low-latency link |
| `engine/card_server.rs` | Starts and stops Lamplight's card server (the only place that does) |
| `mesh_jobs.rs` | Whole jobs between devices (share-jobs.js, job-pick.js): which jobs may go (`job_need`, `away_plan`), which device gets one (`rank`, `Senders`), taking a job in (POST /api/guest/jobs and its events, answers and files) and what a guest job may touch (`guest_cfg`, `may_use`, `hush`) |
| `agent/live/away.rs` | The desk's side of a job sent to another device: sending it, following it, its cards and files, Stop, and a chat with one device |
| `mesh_check.rs` | Check links: each path to each device, timed, and what would be faster |
| `wifi_tune.rs` | The Wi-Fi band: Check, Calibrate (one elevated PowerShell, driven by step files) and Put it back. `Host` is what it needs of the computer |
| `mesh_files.rs`, `mesh_files/tests.rs` | Files, folders and models between devices: `Outbox` (offers, pieces, hashes), `Inbox` (the card, copying, stop, resume, discard), `Side` (all they reach, given by tests), the routes /api/bob-net/files/* and /api/net-files*. Handoff: [../../docs/handoffs/mesh-files.md](../../../docs/handoffs/mesh-files.md) |

## Voice (`voice.rs`, `voice_run.rs`, `voice_talk.rs`, `engine/ears.rs`; groups `voice`, `voice-run`, `voice-writes`)

| File | What it holds |
|---|---|
| `voice.rs` | What hearing and speaking start or send, checked against Bob's own (tests/voice_args.rs); GET /api/talk, /api/voice/samples |
| `voice_run.rs` | POST /api/transcribe, /api/talk/hear, /api/speak, /api/talk/say, /api/voice/sample: whisper-cli, Piper, the kept Kokoro or Chatterbox worker (`Workers`, which also holds the ears) |
| `voice_talk.rs` | POST /api/talk (switches, xAI key, privacy card) and /api/voice/samples/clear; the web ways: Ollama's hearing, an address in config.json, Bob's own ears, Talk with Bob through xAI with Bob's own way taking over |
| `engine/ears.rs` | Bob's own ears: a small Lamplight on the processor, started on the first recording, stopped when quiet or in Gaming mode |
| `equation_reader.rs`, `latex.rs` | Reads the equations `pdf_layout.rs` marks: cuts each from a picture of the page (hayro), and keeps a reading only when two models agree and it holds the signs and numbers the PDF stores there (`settle`). `latex.rs` takes the models' LaTeX apart to compare and writes it one way. Handoff: [equation-reader.md](../../../docs/handoffs/equation-reader.md) |
| `equation_reader_run.rs` | The same inside the app: on while a pack is built (`during`), GLM-OCR then PaddleOCR-VL through `engine/reader.rs`, on the card when free, answers kept in `<library>/equations-read.jsonl` |
| `engine/reader.rs` | The picture text reader: a small Lamplight on the processor with GLM-OCR or PaddleOCR-VL, started on the first picture, stopped after 10 minutes unused or in Gaming mode (agent/picture_text.rs) |
| `secret_box.rs` `save_key` | A key saved in Settings (keys.json), sealed with the locked box |

Handoff: [docs/handoffs/voice-routes.md](../../../docs/handoffs/voice-routes.md)

## Chat and memory writes (`chat_memory/`; groups `chat-writes`, `memory-writes`, `kit-writes`, cut-over)

Slice 9 of the Node-out plan. Handoff: [docs/handoffs/chat-memory-routes.md](../../../docs/handoffs/chat-memory-routes.md).

| File | What it holds |
|---|---|
| `chat_memory/mod.rs` | Shared helpers: the body, the logbook line, today's date in the user's time zone |
| `chat_memory/chats.rs` | Try from here (POST /api/chat/try), Save as test (/api/chat/save-test, my-tests.jsonl; not a question that is already a lesson), Share a chat (/api/chats/share, scrubbed Markdown), Look and Bring in other apps' chats (/api/chats/look, /bring-in: ChatGPT, Claude, Open WebUI, Bob, transcripts), GET /api/fade, Amnesia (GET+POST /api/amnesia) |
| `chat_memory/lessons.rs` | Save as a lesson (POST /api/chat/save-lesson): the question, every step and the answer, in the Lab's lesson set "From my chats"; not a question saved as a test |
| `chat_memory/memory.rs` | Memory edits (POST /api/memory/text), where facts came from (GET /api/memory/sources), Forget a line (/forget), what recall would bring back (/recall), the weekly digest (/api/digest/now, and `check_digest` on the housekeeping timer from Sunday 9 AM to Tuesday) |
| `chat_memory/kit.rs` | Saved prompts (POST /api/prompts), the reference shelf (POST /api/refs, /upright, /update, /delete), own kit delete, restore and purge (/api/own-kit/*) |
| `chat_memory/tests.rs` | Unit tests for what parity can't compare (new ids and times) |
