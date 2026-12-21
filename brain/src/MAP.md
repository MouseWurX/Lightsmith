# brain/src: code map

The Rust port of Bob's brain program. Route by route status: [../PORT.md](../PORT.md). The chat turn and agent loop:
[agent/MAP.md](agent/MAP.md). Routes and their groups (off by default until switched on): `lib.rs` `ROUTES`.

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
| `lab_spec.rs` | The plug-in point for methods whose rules come from the Models project: a spec per method (`brain/specs/<id>.json`, or `<lab>/specs/<id>.json` to try one), its form settings, filled arguments, the program contract (progress and step lines, a report JSON; see docs/lab-recipes.md), GET /api/lab/specs |
| `lab_dials.rs`, `lab_dials_run.rs` | Lightsmith only (group `lab-dials`): the Quality dials, to the Models spec (Bob specs/quality-dials, quick-check). `lab_dials.rs`: parts and groups by tensor name, the setting (setting.schema.json) and its hash, the cache `<lab>/dials/<sha16>/` (manifest, pieces.json, stock pieces, ref/, runs/, sweeps/), resolving a setting to pieces (`plan`), assembling a GGUF from pieces (`assemble`), cutting pieces out of a whole-model file (`cut_pieces`), the engine keys it looks for (`Eng`: LAMPLIGHT_EXPERT_SKIP, LLAMA_TABLE_KEEP/COUNT), the bar file, POST /api/lab/dials, /estimate, /name, /clear. `lab_dials_run.rs`: the jobs (fill, drift, jobs, sweep, save). Quick-check helpers (settings, wikitext-2 text, verdicts, the 12 jobs as a pack) are in `lab_quality.rs`. Handoff: [docs/handoffs/quality-dials.md](../../docs/handoffs/quality-dials.md) |
| `lab_heal.rs` | Heal after a cut (POST /api/lab/heal/plan, /api/lab/heal): the Models recipe on a finished build job's file, then the Lab test of the healed file and drift before and after (lab_quality.rs); run kind `heal` |
| `lab_table.rs` | Train word table (POST /api/lab/wordtable/plan, /api/lab/wordtable, /api/lab/wordtable/compare): Qwen 4 word-pair table only, every other weight frozen, written into the stock GGUF; optional trace import first; held-out jobs stock against trained with the bad-tool-call rate; run kind `wordtable`; recipe `brain/specs/word-table-train.json`; form mode `local` is model 1b (student GGUF taught by a teacher GGUF on this machine, recipe `brain/specs/word-table-1b.json`, program `table_1b.py`). Handoff: [docs/handoffs/word-table.md](../../docs/handoffs/word-table.md) |
| `lab_wicktrim.rs` | WickTrim (POST /api/lab/wicktrim/plan, /api/lab/wicktrim): one size budget, expert cuts and bits per part, WQH files; run kind `wicktrim` |
| `lab_peek.rs` | Peek inside: questions with the expert trace, the expert switch, the usage map's job |
| `lab_usage.rs`, `lab_cut.rs` | The usage map's reads, cut recipes, and the Lab's own cutter |
| `lab_reap.rs` | REAP scoring for the cut: lessons read by Lamplight with the expert trace and its mass (0009), scores per expert, the keep list by REAP |
| `lab_squeeze.rs` | More squeezes in Make a brain: the odd-shaped parts listed as Q2_0, and whether a llama-quantize knows a type or option |
| `lab_gguf.rs` | The Lab's GGUF reader and writer |
| `lab_steps.rs` | Free steps, the training protocol's steps and pipelines |
| `lab_home.rs`, `lab_home_run.rs`, `lab_merge.rs` | The Forge's home ways: mix, stack, take out the refusal habit, Try it first |
| `forge.rs` | The Forge tab: methods, past runs, the run form's plan, the purchase card's checks |
| `forge_run.rs` | Starting and stopping a Forge run from the Lab (POST /api/lab/forge/start, /stop): `node model-lab/forge/forge.mjs`, its process on record in forge-live.json |
| `forge_ways.rs` | The four rented ways (fold experts, blend two, stitch as experts, fewer experts): ready when the Forge has the step; their plan fields and the purchase card's gate; the rental watchdog's files read back (GET /api/lab/forge/watchdog). Handoff: [docs/handoffs/forge-ways.md](../../docs/handoffs/forge-ways.md) |
| `lab_library.rs`, `lab_export.rs`, `lab_survey.rs` | The lesson library, a set exported as a zip, the lesson builder's survey |
| `lab_guard.rs` | Guard rails practice, Save as lesson |
| `lab_filter.rs` | Lightsmith only (group `lab-filter`): the lesson filter (checks, pass/fail counts, `filter.json`), the hand review (`<lab>/lesson-reviews/`, Clean's `--review` form), and the training guards (NEVER-TRAIN mark, held-out jobs in `<lab>/guards/held-out.jsonl`) that the Forge plan, recipes and Pairs check |
| `lab_play.rs` | The shape the Playground's and My Lab's jobs share: the checks before a job starts |
| `lab_learn.rs` | The Learn tab's experiments and Guard rails practice's sandbox turn |
| `lab_library_add.rs`, `lab_hf.rs` | The lesson library's Add a set; brains and sets on Hugging Face (public cards only) |
| `lab_senses.rs` | Give it eyes / Give it ears: finding and attaching a reader |
| `lab_turbo.rs` | The Playground's MTP page and its jobs |
| `lab_context.rs` | The Playground's long-context page and its jobs |
| `lab_diffusion.rs` | The Playground's diffusion brains: try and stop |
| `lab_full.rs` | Bring in a full-size brain (split parts joined) |
| `lab_train.rs` | Lightsmith-only: training the whole model on rented cards, every expert included (the Forge plan's `train_teacher`), card sizing, every model family (`../data/train-families.json`) and which ways the Forge can train it (the Forge's `forge/train-support.json`), GET /api/lab/train-families. Handoff: [../../docs/handoffs/lab-train-every-expert.md](../../docs/handoffs/lab-train-every-expert.md) |

Tests: `../tests/lab_filter.rs` (the filter and guards), `../tests/lab_run.rs` (Quality dials: `quality_dials_*`), `../tests/lab_learn.rs`, `../tests/lab_library_hf.rs`, `../tests/lab_lineage.rs` (the jobs, with fake programs that write a heartbeat so a test can see every program stopped).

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
| `library_get.rs` | Filling the library: readers (text, Markdown, reStructuredText, HTML, CNXML, EPUB, PDF, course zips with their PDFs, Kiwix ZIM, CODATA, PubChem elements, benchmark CSV/JSON rows), the sources the app can get (`../data/knowledge-sources.json`: subject packs, MIT OCW for Engineering), downloads with curl, background jobs; GET /api/knowledge/sources, POST .../sources/get, POST /api/knowledge/packs/folder |
| `zip.rs` `read_entry` | One file's bytes straight from a zip (EPUB pages, docs in source zips) |
| `zip.rs` `collect`, `write_zip` | Writing a zip (the chat's Files Hand, agent/files_hand.rs): files in name order, folders kept when empty, entries over 64 bytes deflated |
| `hands.rs` `post_packs`, `post_mytools`, `post_sandbox` | The Tools page's clicks on tool packs (add from a folder or .zip, switch, remove, Show code), on the Maker's tools (switch, Recently deleted, Show code) and Check the sandbox (hands-routes.js) |
| `recycle.rs` `recycle_with` | Throwing things away without a Brain (the Files Hand): the computer and the way to PowerShell passed in |
| `media_tags.rs` | Tags and names of music, video and photo files (media-tags.js): ID3, FLAC, Ogg and MP4 tags, the date a photo was taken, episode and film names; the chat's Sort and rename Hand (agent/sort_hand.rs) |
| `data/win-offline.cs` | Bob's Windows sandbox program (an AppContainer with no network, the same file, credited in the commit), built with the C# compiler that comes with Windows the first time a command runs offline (agent/hands_run.rs) |
| `schedules.rs` `Schedules` | The Schedules Hand's list (schedules.json): add, change, remove, what is due, marking a run; the clock is everyday.rs's |
| `data/office-uno.py` | Bob's LibreOffice helper (the same file, credited in the commit), built into the chat's Office Hand (agent/office_hand.rs) and written beside the office profile when a job runs |
| `data/bob-apps.ps1`, `data/bob-apps-mac.js`, `data/bob-apps-linux.py` | Bob's Apps Hand helpers (Windows UI Automation, macOS Accessibility, Linux AT-SPI; the same files with Lightsmith's words on the red bar and Lightsmith's window blocked too), built into the chat's Open and use apps Hand (agent/apps_hand.rs) and written to the data folder's `helpers` when the Hand first starts one |
| `painter_run.rs` | One picture or clip from stable-diffusion.cpp: sd-server through its native API (img_gen, vid_gen, the job poll, cancel, the file saved), sd-cli as the fallback (painter.js paint), progress and Stop; `paint` is the front door the chat's make_image and make_video use (agent/making.rs). Handoff: [../../docs/handoffs/making-tools.md](../../docs/handoffs/making-tools.md) |
| `data/bob-audio.py` | Bob's sound-effect helper (AudioLDM 2; the same file, credited in the commit), written to the audio workshop when make_sound runs |
| `library_embed.rs` | Search by meaning: an `Embedder` trait (Lamplight's /v1/embeddings in the app, started by `engine::Engines::start_embed` on the processor), a pack's vectors in `<pack>/meaning/` (signed bytes, length 1), nearest pieces, reciprocal rank fusion with keyword search (`search`, what every lookup calls), `knowledgeEmbedModel` (blank is off); POST /api/knowledge/packs/meaning |
| `library_facts.rs` | Structured facts from a pack: a brain reads each passage and writes thing, property, value, unit entries with their source; disagreements are kept and flagged; output is the `<pack>-facts` pack plus `facts.jsonl` and `conflicts.jsonl`, then Lightwell syncs. Each entry has `scope` (when it holds) and `quality` (its passage's score); damaged passages are skipped (`passage_quality`) and a whole run must pass `facts_fidelity` first. POST /api/knowledge/packs/facts runs it on the rented serverless endpoint (`serverless::job_target`), or with `here` on a brain on this computer (`model`, blank = main brain; `brains_here` lists them) in a Lab server (`lab_run::start_server`) with `slots` passages at once (`extract_parallel`, default 4, at most 8), thinking off, a 200-passage trial or all; a whole run keeps `<library>/<id>-facts.progress.jsonl` and resumes from it. POST /api/knowledge/packs/facts/stop stops a run here. POST /api/knowledge/digest (Library: Digest into knowledge) reads a folder into a pack once, then pulls out every passage's facts, resumable |
| `passage_quality.rs` | Passage quality, Bob's checks (PR 493): `garbled_text`, `stripped_math`, `orphan_fragment`, `superscript_soup`, combined in `passage_quality` (0 to 1). The score rides on each fact (`quality`) into Lightwell; under 0.7 (`LOW_QUALITY`) a fact shows as low confidence |
| `facts_fidelity.rs` | Golden fidelity check: the brain reads `golden_facts.jsonl` (10 passages, 23 known facts) and must score 90% (found / (expected + wrong)) before a whole-pack run here; a resumed run skips it |
| `lightwell.rs` | Lightwell, the knowledge database: one SQLite file `<library>/lightwell.db` rebuilt from each `<pack>-facts/facts.jsonl` when it changes (`sync`). Facts with their scope, quality and topic-tree path (pack > source folders and titles, five levels); installed plugins' knowledge files become rows too (`plugin_entries`, packs `plugin-<id>`). Links table (`relink`, rebuilt when any pack or its `links.jsonl` changes): a value that is another thing's name, a value that mentions one, and a pack's own `links.jsonl`; a link wakes only while both ends' packs are installed and on (`links_of`, `link_counts`). `facts_for`: exact hits that match the question, then facts word and meaning search found, then links (1 hop, 2 at most, each must match the question), then the named things' other facts, at most 8 lines; `search` serves those before passages and is what every lookup calls. GET /api/knowledge/lightwell[?thing=]: packs, links, cross-pack and tree-node links, tree, one thing's facts and links. Handoff: [lightwell-lookup.md](../../docs/handoffs/lightwell-lookup.md) |
| `lightwell_sort.rs` | Sort into knowledge (Lab): a facts pack (any `<library>/<id>-facts/facts.jsonl`, Bob's packs too) or a folder of loose facts; duplicates merged keeping every source; a brain on this computer files each thing into the topic tree 20 at a time (reusing Lightwell's nodes, thinking off); conflicts flagged; output `<name>-facts` with each fact's `path`, `report.json`; resumable (`<id>.sort-progress.jsonl`), Pause/Resume/Stop. GET/POST /api/lab/sort, POST /api/lab/sort/control |
| `library.rs` | The knowledge library: packs in `<home>/knowledge/<id>/` (pack.json plus a tantivy index on disk), built from fact files with a swap-in, searched across the packs that are on; `knowledgePacks` ticks one off; GET /api/knowledge/packs, POST .../import, .../switch, .../remove |

The switch is Settings > Tools, Look up knowledge (`knowledgeLookup`, `knowledge::SWITCH`), kept in `config.rs`
`LIGHTSMITH_KEYS` with `knowledgePacks`. Handoffs: [docs/handoffs/knowledge-star-citizen.md](../../docs/handoffs/knowledge-star-citizen.md),
[docs/handoffs/knowledge-library.md](../../docs/handoffs/knowledge-library.md).

## Serverless cloud GPUs (`serverless.rs`; group `serverless`)

Lightsmith's own, not part of Bob: a big open model on a RunPod serverless (load balancing) endpoint with Lamplight
as the server. Off by default twice over: the route group is off, and the RunPod (serverless) service must be on with
its privacy card and key. Nothing here creates or rents anything on RunPod.

| File | What it holds |
|---|---|
| `serverless.rs` | The endpoint's address from the rental's `endpointId`; health (`/ping`: ready, loading, starting, refused); `wake` (asks until ready or the time limit); the month's limit check; the cost line and estimate; ledger rows (`rentals-ledger.json`, marked as estimates); `current` (the endpoint in the Rented brain slot, for the chat path); making an endpoint on RunPod (`plan_of`, `pool_for`, `create_body`, `made`, API v2 through `Fetch::send_web`); a cached Hugging Face model (`hf_repo`, `model_reference`, `cached_dir`, `save_input`, `attach_model`, RunPod GraphQL `saveEndpoint`); GET /api/serverless, POST /api/serverless/wake, /status, /create |
| `rent.rs` | The rental list it reads (service `runpod-serverless`); keeps `storagePerMonth`, `idleSeconds` and RunPod's own `address` when set; `add_made`, `*_pub` helpers for serverless.rs |

Doc: [docs/serverless-runpod.md](../../docs/serverless-runpod.md). Handoff:
[docs/handoffs/serverless-runpod.md](../../docs/handoffs/serverless-runpod.md).

## Cloud brains (`cloud_brains.rs`, `agent/remote.rs`)

A cloud model as the chat brain, off by default (`cloudBrains`). Handoff:
[../../docs/handoffs/cloud-brains.md](../../docs/handoffs/cloud-brains.md).

| File | What it holds |
|---|---|
| `cloud_brains.rs` | The services (fixed addresses, key names, where the data goes) and brains (`SERVICES`, `BRAINS`), GET /api/cloud-brains (`list`), POST /api/cloud-brains/use (`use_brain`), the turn's where-it-goes line (`where_line`), the privacy card (`privacy_card`), what the turn needs to reach one (`remote`) |
| `agent/remote.rs` | One streamed reply from a server elsewhere: the body fitted per service (`adapt`, `Style`), thinking read from the built request (`thinking_of`), the request through `outside::Fetch::send_web` with the key on curl's standard input (`chat`) |
| `config.rs` `LIGHTSMITH_KEYS` | Settings only Lightsmith has (Bob's generated tables don't list them) |
| `settings_write.rs` `privacy_gate` | The Cloud brains privacy card before the switch turns on |
| `agent/live.rs` `Live::reply`, `Live::cloud_remote` | A cloud brain skips loading and goes through remote.rs; its failures are said plainly |

## Skills (`skills.rs`, `../skills/`)

Lightsmith's own, not part of Bob. Off by default: nothing loads until settings.json has `"skills": true` (Settings,
Tools, "Skills"). Short how-to-work guides, no facts.

| Where | What |
|---|---|
| `../skills/*.md` | The built-in skills, one per job and one per topic; [../skills/MAP.md](../skills/MAP.md) lists them and the file format |
| `skills.rs` | Reading skills (built-in, then `<home>/skills/*.md`), the switch, the job notes, the `use_skill` tool and its answer, `/name` |
| `agent/flow.rs` | The chat's skill in the turn note, `/name` as a hidden note, the reviewer's skill at the end of its job |
| `agent/tools.rs` | `use_skill` last in the tool list; `schema_for` knows Lightsmith's own tools (`lookup`, `use_skill`) for the call check |
| `agent/run_tools.rs`, `agent/handoff.rs` | Runs `use_skill` (look-only, read-only) |
| `hk_brain.rs`, `routine_run.rs` | Housekeeping's and a routine "Ask the brain" step's skill |
| `config.rs` `LIGHTSMITH_KEYS`, `settings.rs`, `settings_write.rs` | The switch |

Handoff: [docs/handoffs/skills.md](../../docs/handoffs/skills.md).

## No data out (`no_data_out.rs`)

The owner's rule (Dec 7, 2026): nothing Lightsmith ships or starts may send usage data. Always on, no setting.

| Where | What |
|---|---|
| `no_data_out.rs` `SWITCHES` | Every tool's off-switch environment key, from Bob's phone-home scan; `FILE_SWITCHES` and `NO_SWITCH` list the rest |
| `runner.rs` `command` | Sets the switches on every program started through `Outside` (uv, Python, voice, painter, office) |
| `lab_run.rs` `command`, `lab_challenge.rs` `run_tool_lines` | The same for the Lab's programs  |
| `lab_survey.rs` `office_job` | Writes LibreOffice's profile settings (update check, crash reports, usage collection off) first |
| `hands.rs` `mcp_presets` | MCP presets without the third-party Blender add-on |
| `../../app/src/host.rs` | Sets the switches on Bob's brain program and bob-core (shares `no_data_out.rs` by path) |

Not touched: the engine launcher (Lamplight sends nothing). Tests: `no_data_out.rs` unit tests,
`../tests/no_data_out.rs` (every started program gets the switches; `--ignored`: network recording with real tools).
Handoff: [docs/handoffs/no-data-out.md](../../docs/handoffs/no-data-out.md).

## Engine install and pin

| File | What it holds |
|---|---|
| `data/engine-releases.json` (made by `tools/engine-releases.mjs`) | Where each engine is fetched from. Lamplight (`brainengine`): repo `MouseWurX/Lamplight`, tag and checksums in `brainEnginePin` (Lightsmith's own pin since Dec 7 2026, kept by the generator). |
| `releases.rs` | `brain_engine_pin`, `engine_for`, `find_release`: the release and file for this computer. |
| `engine_install.rs` | `install_overlay`: Lamplight's files on top of llama.cpp's tested build (b12359). |
| `engine_keeper.rs` | Updates an installed Lamplight that isn't the pinned one. |
| `engine/args.rs` `be_number`, `settings.rs` `brain_engine_number` | Lamplight's release number from `lamplight-<n>b<base>` (and the older `brain-engine-<n>b<base>`). |
| `engine/args.rs` `vulkan_build`, `VULKAN_MARGIN_KEY` | Vulkan builds get `LLAMA_GUPPI_MARGIN_MIB=2048` until Lamplight 52 sets it itself. |

## Instant file search (`file_index/`; route `GET /api/core/find-files`, always on)

Lightsmith's own (Bob had none), on by default (config.json `fileSearch` false switches it off). Details: [file_index/MAP.md](file_index/MAP.md).

| File | What it holds |
|---|---|
| `file_index/mod.rs` | The settings (`plan`), the background thread (`Service`, `shared`, `start_if_on`), the route (`get_route`) and the find_files tool (`tool`, `tool_on`) |
| `file_index/index.rs`, `fuzzy.rs` | The index and its search: fuzzy match, typos, ranking |
| `file_index/walk.rs`, `store.rs` | Walking the folders (only changed ones after the first walk) and the copy kept on disk |

## Reminders, memory and notes (`reminders.rs`, `saving.rs`, `housekeeping.rs`, `agent/notes.rs`, `agent/recall.rs`)

| Where | What |
|---|---|
| `reminders.rs` | The reminder timer (every 15 s, started in `lib.rs` `desk()`): due reminders become a `reminder` event (title, time, repeat, urgent, quiet), repeating ones move on to their next time (`next_repeat`: daily, weekdays, weekly, monthly, yearly), all under the one-writer lock so two brain programs never pop the same reminder |
| `saving.rs` `one_writer` | The lock Bob's saving.js uses (`<file>.lock`, "pid ms", taken over when stale or its program is gone) |
| `agent/run_tools.rs` | The `reminders` tool (repeats, urgent), `remember` (forget, keep until a day), `list_folder` (sort by newest or biggest), quick notes on `notice_board` |
| `agent/notes.rs` | Quick notes and Auto notes (notes.js): note, find, take away, the notes that fit a message |
| `agent/recall.rs` | What each message carries: pinned messages, memories that fit (per project when Per-project memories is on), Auto notes, and expired memories left out |
| `housekeeping.rs` `drop_expired_memories`, `hk_brain.rs` | Expiring memories: lines past their day leave the memory file on the idle tick, after a backup |

The window side: `../../core/src/relay.rs` (Node's reminders while the Rust agent answers /api/events), `../../app/src/main.rs` `reminder` (the pop-up), `../../pages/chat/src/model.rs` (the note in the chat). Handoff: [docs/handoffs/reminders-memory-folders.md](../../docs/handoffs/reminders-memory-folders.md).
