# Handoff: knowledge library for benchmarks

The owner's ask (Dec 7, 2026): stock the cold-knowledge lookup and the agentic workflows with facts and reference
knowledge that help on the big public benchmarks, with an on/off switch so the benchmarks can be run both ways and
compared. Targets named: GPQA Diamond, Humanity's Last Exam, AIME, MATH-500, SWE-bench Verified, Terminal-Bench.
He chose to put the benchmark sets themselves (questions and answers) in as a pack of their own, so books-only and
books-plus-answers can both be tested. Facts reach models only through lookup, never training.

Plan (approved, "all four" parts): https://claude.ai/artifact/FkaEitwbiEg8szntcDXkwD

## Parts

1. **Library, disk index, switch** (PR 80). Done, see below.
2. **Pack builders** (done, see below), run in the app on the owner's computer (the cloud can't reach Wikipedia, OpenStax or
   Hugging Face): OpenStax textbooks (CC BY 4.0), Wikipedia science, maths and computing (CC BY-SA 4.0), ProofWiki
   (CC BY-SA), CODATA constants and tables (public domain), Python and Rust docs, the SWE-bench projects' docs,
   shell manuals (tldr-pages CC BY 4.0, GNU manuals GFDL), optional whole English Wikipedia, "add a folder of your
   books" (PDF, EPUB, text; the owner has gigabytes on an old drive; stays on his computer), and the benchmark pack.
   A Knowledge library section in Settings lists packs with a Get button and a tick box each.
3. **Benchmarks with and without lookup** (done, see below): one choice on the Benchmarks page runs a pack twice and shows both in
   Compare; lookup-on scores are labelled "Knowledge system test". Your own packs read GPQA Diamond's CSV, HLE (text
   questions; picture questions only with a vision model), AIME (integer answers) and MATH-500 (tidied final answer).
   GPQA is gated and its makers ask that it is never reposted: the app never ships or uploads it.
4. **Container harness** for SWE-bench Verified and Terminal-Bench: each task in Docker with Lightsmith's agent loop
   on a Lamplight model. the desktop needs Docker Desktop.

## What part 1 built

- `crates/brain/src/library.rs`: packs in `<home>/knowledge/<id>/` (pack.json and a tantivy index). `build` writes into
  `<id>.building` and swaps it in only when whole (a failed build keeps the old pack). `search` merges the best
  pieces across the packs that are on. Kinds: reference, benchmark, yours. A benchmark pack's pieces say so in the
  tool's answer.
- Switch: Settings > Tools, **Look up knowledge** (`knowledgeLookup`, off by default). Per-pack tick:
  `knowledgePacks: {"<id>": false}` (on by default once installed).
- The `lookup` tool (agent/tools.rs, run_tools.rs) now also searches the library and names the packs that are on.
  GET /api/knowledge returns library pieces under `library`.
- Routes (group `knowledge`, off until switched on like every group): GET /api/knowledge/packs, POST
  /api/knowledge/packs/import `{id, name, kind, licence, source, file}` (a fact file of JSON lines on this
  computer; local callers only), POST .../switch `{id, on}`, POST .../remove `{id}` (local only).
- Dependency: tantivy 0.27 (MIT), no zstd, stop words or stemmers.

## What part 2 built

- `crates/brain/src/library_get.rs`: readers for text, Markdown, reStructuredText, HTML/XHTML, OpenStax CNXML, EPUB, PDF
  (own reader since 23 Dec, see [lightwell-reader.md](lightwell-reader.md)), Kiwix ZIM (zstd via ruzstd, xz via lzma-rs), CODATA's table, PubChem's periodic table, and benchmark
  rows (GPQA CSV with wrong choices, JSON lines, JSON arrays, Hugging Face dataset-viewer JSON). Pieces of about
  1,100 characters under their headings; Wikipedia's reference and link sections left out.
- `crates/brain/data/knowledge-sources.json`: one pack per subject (the owner's ask, Dec 7: "break it into sections", not all of
  Wikipedia). Mathematics, Physics (with CODATA constants), Chemistry (with the periodic table), Biology, Medicine,
  Astronomy, Computing (with Python docs), History, Geography, Sociology: each that subject's Kiwix Wikipedia set (newest
  found from the folder listing) plus the matching OpenStax books. Also Shell and command line (GNU manuals, tldr),
  Python projects SWE-bench uses (their docs folders), and General knowledge (every Wikipedia article's opening
  section, 13 GB, for HLE). Engineering (Kiwix has no engineering set) is 23 MIT OpenCourseWare courses: civil and
  structural, mechanical, fluids and heat, materials, electrical, chemical, aerospace and nuclear. MIT courses also
  extend Physics (8), Chemistry (11: general, inorganic emphasis, organic I and II, advanced organic, physical, lab
  techniques) and Mathematics (6); Chemistry adds the NIOSH Pocket Guide to Chemical Hazards for safety (public domain).
  Course zips are read for their pages and PDFs (an unreadable PDF is skipped). OCW is CC BY-NC-SA 4.0: downloaded on
  your computer for your own use, never redistributed. The owner's ask, Dec 7. Downloads go to
  `<home>/knowledge/.downloads/<id>/` and are deleted once built (kept for another try when an item failed). One
  failed item is named and skipped.
- Routes: GET /api/knowledge/sources, POST /api/knowledge/sources/get `{id}` (background job), POST
  /api/knowledge/packs/folder `{path, kind: yours | benchmark}` (your books, or benchmark files as the benchmark pack;
  read where they are, never copied).
- Settings > Tools > **Knowledge library** (Open): your packs with a tick and Remove (second press), Get a pack with
  size, licence and what it helps, progress while a job runs, and Add a folder. Picture: `panel-library.png` from
  the shot program.

Checked Dec 7 from the cloud and the owner's browser: Kiwix's folder listing and topic file sizes, the OpenStax
osbooks repositories, the Python 3.12 text archive, the GNU Coreutils text manual, every MIT OCW course zip address
(from each course's download page) and the NIOSH guide's PDF address. Not yet downloaded on a real
computer: every source. OpenStax's repositories say CC BY-NC-SA 4.0 in some READMEs while openstax.org says CC BY 4.0;
the app downloads them on your computer for your own use and never redistributes them.

## What part 3 built

- `crates/brain/src/lab_bench_import.rs`: GPQA Diamond, Humanity's Last Exam (text questions; picture ones left out), AIME
  2024 and MATH-500 as your own Benchmarks packs, by name from Hugging Face's dataset viewer with your HF_TOKEN
  (headers on curl's standard input) or from a downloaded CSV/JSON file. GPQA's choices are shuffled by a fixed hash
  and marked by letter; AIME by number; MATH-500 and HLE short answers by the new "math" check (final answer tidied:
  \boxed{}, "Answer:", LaTeX spacing, \dfrac, degrees, numbers compared as numbers). Items get 2,048 tokens; thinking
  stays off. Routes: POST /api/lab/benchmarks/import `{set}` or `{path}`, GET /api/lab/benchmarks/sets.
- Benchmarks, Options: **Run with and without lookup** (`lookup: "both"`). Each of your own packs runs twice; the
  second pass is `<id>+lookup`, titled "(knowledge system test: lookup on)", with the lookup tool over the library
  packs that are ticked on and plugin facts (never your chats); up to three lookups a question, each logged.
- Not checked: the Hugging Face dataset and config names (Idavidrein/gpqa gpqa_diamond train, cais/hle default test,
  HuggingFaceH4/aime_2024 default train, HuggingFaceH4/MATH-500 default test) from a real computer.

## What part 4 built

- `crates/brain/src/lab_harbor.rs`: SWE-bench Verified and Terminal-Bench 2.0 as agent benchmarks, read as Harbor task folders
  (both ship in that format: `harbor download swe-bench/swe-bench-verified`, or a clone of
  github.com/laude-institute/terminal-bench-2, Apache-2.0). Per task: pull `docker_image` (or build `environment/`),
  start it sleeping, let Lightsmith's agent work with `run_command` (and `lookup` on the knowledge system test pass,
  up to 40 turns), copy `tests/` in, run `test.sh`, read `/logs/verifier/reward.txt`. Reward 1 is right. The container
  is removed however the task ends. docker-compose tasks are skipped and counted. Docker is a trait; tests use a fake.
- Benchmarks: "Import benchmark file" also takes a task folder (`lab_bench_import::harbor_pack`), making your own pack
  with `harbor` set; `lab_packs::run_my_pack_with` runs such a pack through `lab_harbor`. About 8 minutes a task.
- Needs Docker Desktop on the computer (the owner's call to install). SWE-bench images are large (several GB each);
  try a few tasks first. Not yet run against real Docker or a real task.

## Meaning search (its own PR, after part 4)

- `crates/brain/src/library_embed.rs`; setting `knowledgeEmbedModel` ("Search by meaning", Tools, advanced, blank = off).
- Library panel: each pack shows "Build meaning index" once a model is named; progress runs as the pack's job.
  POST /api/knowledge/packs/meaning `{id}` does the same, so a long build can also be a job queue job (a curl to the
  app's local address).
- Engine: `Engines.embed` (tag `-embed`, port `embedPort` else the main port plus two, files
  `llama-server-embed.*`), `Opts.embed` adds `--embedding`. Always on the processor for now: unproven in our lab, as
  we have yet to test, whether a small model on the card is worth the memory it takes from the brain.
- Speed: brute-force dot products over signed bytes. About 400,000 pieces of 384 numbers is 150 MB in memory per
  pack; fine on the desktop, but untested.
- Not yet checked: any real embedding model on Lamplight, the lift on any benchmark (run Benchmarks with and without
  lookup, once with meaning search and once without).

## Checked

- Unit tests: library.rs (build, search, odd query characters, tick off, rebuild and failed rebuild, several packs
  and kinds, bad folders), knowledge.rs (library lines in the tool's answer). Workspace build and tests.
- Not yet checked in the app. Lookup's lift on any benchmark: unproven in our lab, as we have yet to test.

## Next step

Meaning-based search beside the keyword search (Models' ask, Dec 7): a small swappable embedding model, vectors beside
the index, reciprocal rank fusion, off by default. On the owner's computer: Get "Physical constants and the periodic table" first (under 1 MB) to see a pack build end to end,
then the Wikipedia science sets.

## Code map

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md) "Lookup", `lab_harbor.rs`, `lab_bench_import.rs`
- `crates/ui/settings-catalog.json` key `knowledgeLookup`

## Structured facts (in progress)

- `crates/brain/src/library_facts.rs` (code map: crates/brain/src/MAP.md): a brain reads each passage of a pack and writes entries (thing, property, value, unit, source). Entries about the same thing and property with different values are kept and flagged in `conflicts.jsonl`, never merged. The entries become the `<pack>-facts` pack, so lookup finds them by keyword or meaning.
- The brain is the owner's pick (7 Dec): our own uncensored Qwen 4 35B-A3B (IQ4_XS GGUF), the same brain that will use the facts. It runs on a rented RunPod serverless endpoint (serverless.rs) with Lamplight 49 or later, which loads Qwen 4; the worker image bump belongs to the serverless thread.
- Library panel: "Pull out facts: try 200 passages" and "Pull out all facts" on each pack, shown only when a serverless endpoint is in the Rented brain slot, with its name and hourly price. POST /api/knowledge/packs/facts {id, all}. It checks the month's rental limit, wakes the endpoint, sends each passage with reasoning_effort "off" and temperature 0, and adds the time to the rentals ledger.
- The extraction rules are a job skill, `crates/brain/skills/extract-facts.md` (owner's ask, 7 Dec). The reply format stays fixed in `library_facts::FORMAT` because `parse` depends on it. Your own extract-facts.md in the skills folder replaces the rules when skills are on; otherwise the built-in one is used.
- On this computer (8 Dec, owner's pick: trial free on npc first): "Pull out facts here: try 200 passages" and "All, here" on each pack. POST {id, all, here: true}. It takes the main chat brain (models.bob; refuses serverless and cloud ids), starts its own Lab llama-server for the run (8192 context, one slot), sends each passage the same way (reasoning_effort "off") and stops the server after. It holds the graphics card while it runs, so on npc it goes through the job queue.
- Tested with a fake brain (5 tests). Not checked in the app; no real run yet.
- Next: a 200-passage trial on npc with the owner's Qwen 4 (packs on npc first), then the topic tree and name-based links, merging agreeing facts, shrinking packs to facts plus pointers, and a Lab item "Digest into knowledge". Working name for the knowledge base: Lightwell.

## Lightwell database (8 Dec, owner's go)

- Code map: `crates/brain/src/lightwell.rs`, `crates/brain/src/library_facts.rs` (crates/brain/src/MAP.md); Library panel in `crates/ui/src/panels.rs`.
- SQLite file `<library>/lightwell.db`: table `facts` (pack, thing, property, value, unit, keys, tree path, source,
  passage, disputed) and `packs` (stamp of each facts.jsonl). `sync` re-reads a facts.jsonl when its size or time
  changes and drops packs that are gone; it runs before every lookup and after every facts job.
- Lookup (`lightwell::search`, used by the lookup tool, GET /api/knowledge, Lab challenge and dials runs): exact
  thing hits, then links 1 hop (`HOPS`, at most `MAX_HOPS` 2) that still match the question, at most 8; then
  `library_embed::search`, minus passages that only repeat a given fact. Packs switched off are left out.
- Facts job on this computer: `model` (any brain here, blank = main) and `slots` (default 4, at most 8). The Library
  panel shows "Read with" when more than one brain is here.
- Tested with fakes (lightwell 6 tests, library_facts parallel-equals-serial). Not checked in the app.
- Next: the npc trial (35B, then the 4B on the same 200 passages; runner thread), then propose the owner's idea:
  several 4Bs read each passage, agreed facts kept, the 35B judges only disagreements (two passes on one card).
  Merging agreeing facts and normalising units, shrinking packs to facts plus pointers, the Lab item "Digest into
  knowledge", and the public Lightwell page with sources and licences.
- Digest into knowledge (8 Dec, owner's ask: runs without Claude): Library section "Digest into knowledge" and POST
  /api/knowledge/digest (folder, pack name, brain) read a folder into a pack once, then every passage, 4 at a time,
  resumable from `<library>/<id>-facts.progress.jsonl`; Stop (POST /api/knowledge/packs/facts/stop) and Resume.
  How-to for people and agents: [docs/lightwell-digest.md](../lightwell-digest.md). Tests: resume reads no passage
  twice; ids from names. Not checked in the app.
- Sort into knowledge (8 Dec, owner's "build it now"; also called the knowledge merger): Lab > Build > Sort into
  knowledge (`crates/pages/lab/src/tools/sort.rs`, `crates/brain/src/lightwell_sort.rs`). Bob checked first: Bob PR 485 (Digest into
  knowledge) has no merge or sort; its `<pack>-facts/facts.jsonl` packs are inputs here before any import. Duplicates
  merge keeping every source; things are filed 20 to a request into Topic > Category > Subcategory > Section, reusing
  Lightwell's nodes; conflicts flagged; output `<name>-facts` with `path` per fact plus `report.json`; Lightwell's
  tree takes `path` from facts.jsonl when present. Resumable; Pause, Resume, Stop. Tests with a fake brain (4). The
  owner tests it on his own unsorted knowledge; not run on his data from here. Not checked in the app.
- Knowledge pipeline correction (20 Dec, the owner's "finish it tonight"): Bob PR 493 ported. Passage quality
  (`crates/brain/src/passage_quality.rs`, Bob's four checks and score; facts under 0.7 show as low confidence), rules v2 in the
  extract-facts skill (`scope`, skip damaged maths, copy exactly, no labels as things), `check_fact` (stand alone,
  numbers and names must be in the passage) with rejects.jsonl, `scope` and `quality` in Lightwell, golden 90% brain
  check before whole runs (`facts_fidelity.rs`). Item 7 rename sweep: [docs/knowledge-pipeline.md](../knowledge-pipeline.md).
  Plugin knowledge files (TACCO ships, mining) become Lightwell rows on sync (`lightwell::plugin_entries`). Not ported:
  Bob's page check by a person, OCR. Not checked in the app.

- 20 Dec (later): TACCO gains `knowledge/items.jsonl`, 1,135 ship components, weapons, mining heads and modules, gadgets and armour (patch 4.10.3) from the Star Citizen Wiki API v2 `/api/v2/items`, with UEX-reported shop prices and dates. Read through the built-in browser at 20 s a page (the cloud is refused by that host). Lightwell turns them into table rows on sync. Next: crafting, missions, cross-checks against erkul and cstone, and a 5.0 refresh once the API moves.
- 21 Dec: Star Citizen 5.0 facts mined from the player's own install (no downloads): `crates/pages/plugins/tools/sc-install/sc_install_dump.py` copies the game-data records on npc (job through the device runner), `sc_install_facts.py` writes TACCO `knowledge/crafting.jsonl` (1,720 blueprints: parts, craft time, quality effects, missions that hand them out) and `knowledge/missions.jsonl` (786 contract missions: giver, systems, hauling asks, reputation, blueprint rewards). Cross-check: Omnisky III Cannon recipe matches the wiki's 4.10.3 data. Not yet: legacy mission-board entries (MissionBrokerEntry), 5.0 item stats (items.jsonl is still the wiki's 4.10.3), mission pay (worked out at offer time), and TACCO re-reading the install by itself on a game update.
- 21 Dec: items.jsonl refreshed to 5.0 (`sc_install_items.py`): 1,133 of the wiki's 1,234 items matched by name and type in the 5.0 game files get 5.0 stats (shields, power, coolant, quantum, health, distortion); weapons add the wiki's 4.10.3 damage numbers, labelled; UEX prices stay labelled 4.10.3 with their dates; 101 unmatched (mostly ship armour) keep 4.10.3 and say so; 44 items only in 5.0 added. 1,278 facts.
- 21 Dec: locations.jsonl, 915 named star-map places (5.0) with parent, system, services, respawn, jurisdiction (`sc_install_locations.py`); the star map holds no coordinates. Shop prices are not in the game files: `uex_prices.py` saves UEX's 5.0 prices (public API) for the item facts. Dropped stray __pycache__ from the repo.
- 21 Dec: UEX 5.0 prices (uex-5.0, public API via npc) now price items (540) and armour (813); trade.jsonl has 128 commodities' best buy/sell places; ship guns get 5.0 damage, fire rate, speed, range from ammoparams (161); personal weapons keep the wiki's 4.10.3 numbers, labelled (magazine ammo not traced yet); armour.jsonl has 2,683 personal armour pieces (damage reduction, temperature, radiation, storage).
- 21 Dec: enemies.jsonl, 37 facts from 5.0 record names: ground enemies by faction (armour, weapons, roles), ships each faction's AI flies, creatures and variants. No health or damage numbers yet (health templates not dumped).
