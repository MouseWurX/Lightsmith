# Decisions

Append-only: add new entries at the bottom, never edit old ones. If a decision changes, add a new entry that says
which one it replaces. Format: date, decision, why.

- **2026-11-30. Rewrite Bob in Rust.** Bob (Electron) was too heavy for handhelds with shared memory. A Tauri shell
  (Bob Light) was tried first and measured heavier on Windows (its web view is its own Chromium), so the new app
  draws its own interface in Rust with no web engine.
- **2026-12-01. The name is Lightsmith.** Bob's successor. MouseWurX stays the umbrella name; Lamplight stays the
  engine.
- **2026-12-01. Bob keeps working until Lightsmith beats it.** Nothing changes in Bob until Lightsmith beats it on
  the same tests and can be downloaded. Then one last Bob update points to Lightsmith and offers to move settings
  and chats; after that Bob gets security fixes only until an end-of-support date.
- **2026-12-01. Standard industry terms in the app.** The Rust app uses standard industry terms in what users
  read; code and Bob's files keep their old names until renamed.
- **Port rule. Parity before switching.** Each route group moves from Node to Rust only with a parity test against
  Bob's real brain (see `crates/brain/PORT.md`).
- **2026-12-06. One rule file for all agents.** `AGENTS.md` holds the rules; `CLAUDE.md` and `GEMINI.md` load it.
  The repo, not any chat or agent memory, is where work state lives.
- **2026-12-06. Lightsmith carries Bob's history.** Bob's commits were merged in with `git merge -s ours` (history
  and contributors, no files). Bob's repository is not renamed, so Bob's own update check keeps working; at launch,
  open Bob issues move here and Bob is archived with a link.
- **2026-12-06. Release runbook first.** Releases follow `docs/RELEASES.md`: tags `vX.Y.Z`, `SHA256SUMS.txt` with GitHub
  artifact attestations, a fixed hardware test order.
- **2026-12-06. Plugins keep their own data in `<home>/plugin-data/<id>/`.** An update replaces a plugin's folder,
  so settings and recordings a plugin view keeps (TACCO's game folder and recordings) live beside
  it instead. Removing a plugin leaves that folder.
- **2026-12-06. TACCO reads Star Citizen's local telemetry with our own small gRPC reader.** The game serves an
  undocumented gRPC stream on 127.0.0.1 (address in Game.log). We use h2 plus a hand-written protobuf reader instead
  of tonic and generated code, to keep the app small; read-only (the game's action calls are not used), and only an
  address on this computer is ever read.
- **2026-12-07. Cloud brains: a cloud model can be the chat brain, off by default.** One switch, "Cloud brains",
  shows a privacy card before it turns on; a cloud brain is then picked in Models, Cloud, and every turn on it says
  where the chat is going. Service addresses are fixed in `crates/brain/src/cloud_brains.rs` (a settings file can't redirect
  chats); keys go to curl on its standard input only; no usage data or app headers are sent. Thinking is never at a
  service's maximum. Bob had cloud helpers only; this is new. Handoff: `docs/handoffs/cloud-brains.md`.
- **2026-12-07. No data out.** The owner's rule: nothing Lightsmith ships or starts may send usage data, MCP servers
  included. Every program Lightsmith starts gets each tool's documented off switch (`crates/brain/src/no_data_out.rs`, the
  list from Bob's phone-home scan of the same day, reused rather than redone). It is always on with no setting: the
  "off by default" rule is for features, and sending usage data is never a feature. Tools with no switch (uv) ship as
  a trimmed copy of our own. The third-party Blender MCP add-on preset is left out.
- **2026-12-07. A knowledge library for benchmarks, searched on disk.** The owner wants lookup stocked with
  reference knowledge for the big public benchmarks (GPQA Diamond, Humanity's Last Exam, AIME, MATH-500, SWE-bench
  Verified, Terminal-Bench) and an on/off switch to compare. Packs live in `<home>/knowledge/` so updates never touch
  them, and are searched with tantivy (pure Rust, MIT, BM25 on disk) because gigabytes don't fit knowledge.rs's
  in-memory index. The owner chose to put benchmark questions and answers in too, as a pack of their own that can be
  ticked off; runs made with lookup on are labelled knowledge system tests, never the model's own score. Facts still
  never go into training. Handoff: `docs/handoffs/knowledge-library.md`.
- **2026-12-07. Skills are harness instructions, not training.** How-to-work knowledge (reviewing, citing, Lean proofs,
  model work) ships as short Markdown skills the harness loads on demand (`crates/brain/skills/`, `crates/brain/src/skills.rs`),
  editable at any time and working with every model. Training is kept for what a small model still fails after a skill
  is tried (the Lab quiz decides). Each job's own skill loads by itself; topic skills are picked by the model from a
  one-line list (`use_skill`) or forced with `/name`; the app never guesses with hints of its own. Nothing goes into the
  system prompt, so the engine's prompt cache holds. The tool-packs switch, also labelled "Skills" before, is now
  "Tool packs".
- **2026-12-07. Lab changes no longer wait on the owner's review.** The owner's rule: a Lab change merges once it
  works and a person can use it easily in the app; the Lab left docs/ARCHITECTURE.md's review-required areas (spending
  money and renting machines stay there). Lab work, rentals and tests included, goes through the app's own Lab tools,
  not side scripts.
- **2026-12-07. Search by meaning beside keyword search, with a swappable model.** The Models project's ask, which the
  owner forwarded: lookups should find passages worded differently ("velocity" for "speed"). Each pack can carry a
  vector for every piece (signed bytes, scaled to length 1, beside its tantivy index), and a lookup blends keyword and
  meaning results by reciprocal rank fusion (k = 60), ties by pack and piece id so the prompt cache holds. The model
  is whatever GGUF embedding model Settings > Tools > Search by meaning names (blank is off, the default); the Models
  project picks it (Bob app/model-lab/specs/). It runs on its own Lamplight server through the engine launcher, always
  on the processor, so it never takes the card from the brain. Vectors from one model are never compared with
  another's. Brute force over the vectors, no approximate index, until a pack proves too slow.

- **2026-12-07. Lightsmith pins Lamplight itself.** The engine comes from `MouseWurX/Lamplight` releases named
  `lamplight-<n>b<base>`, starting with `lamplight-48b12359` (the first that loads Qwen 4), not from Bob's
  `brain-engine-` releases. The generator (`crates/brain/tools/engine-releases.mjs`) keeps the pin. Qwen 4's MTP stays off
  until a Lamplight release with the draft-mtp fix (patch 0300).
- **2026-12-08. Lamplight 49, and Qwen 4 MTP from it.** The pin moves to `lamplight-49b12359`, whose patch 0300 stops
  draft-mtp crashing on Qwen 4, so Qwen 4 uses its MTP head from Lamplight 49 on (`QWEN4_MTP_FROM_BUILD`). Older
  Lamplight still never gets asked for it.
- **2026-12-08. Lamplight 50.** The pin moves to `lamplight-50b12359` (CUDA 13; Windows zip and Linux tar.gz, both
  checked against the release's `.sha256` files and by hashing the downloads). 50 is 49 plus `/health` answering 204
  while the model loads when `LAMPLIGHT_HEALTH_LOADING=204` is set. Lightsmith does not set that key yet, so the
  launcher behaves as on 49. The RunPod worker image stays on 49 until its own thread rebuilds it.
- **2026-12-08. Look up knowledge is on by default.** The owner's Star Citizen ship quiz on npc (Qwen 4 35B-A3B,
  low effort, 100 questions): 6 right alone, 100 right with lookup, median 1.4 s an answer, and lookup found the right
  fact every time (an earlier run the same day: 12 and 100). That is the test that shows a gain, so the switch now
  starts on; `"knowledgeLookup": false` turns it off. Left at its default, the tool is offered only when a plugin's
  facts or a library pack are installed (then Topics and older chat are searched too), so a home with neither sends
  the same requests as before; switched on by hand, Topics and older chat alone are enough. Scores with lookup on stay labelled knowledge system tests, not the model's own.
- **2026-12-08. Lightwell, the knowledge database, is SQLite beside the search index.** The owner's go: facts pulled
  out of the packs go into one SQLite file (`<library>/lightwell.db`, rusqlite with SQLite bundled, so nothing is
  installed), with each fact's place in a topic tree and links between topics by name. A link exists only while both
  ends are in the database, so dropping a pack drops its links. tantivy stays for finding passages by words and
  meaning, which SQLite's own text search ranks worse. Lookup order: exact table hits (a thing the question names)
  first, then links one hop by default and two at most (six hops reach any topic, so further is noise), each hop's
  fact still matching the question, about 8 fact lines at most; then word and meaning search. The `facts.jsonl`
  files stay the plain record any program can read; the database is an index over them and is rebuilt from them. On
  by default, as part of Look up knowledge.
- **2026-12-08. Pulling out facts reads several passages at once.** On this computer the job starts its own server
  with 4 slots (at most 8) and reads 4 passages side by side; the pack comes out in passage order, the same as one at
  a time. The reading brain can be any brain on this computer, not only the main one, so a small and a large brain
  can be compared on the same passages. Speed gain unproven in our lab, as we have yet to test (the npc trial).
- **2026-12-20. Facts carry a scope and a quality score; made-up facts are left out and logged.** Ported from Bob
  PR 493 (handoff 47). Each passage is checked for text a reader got wrong (garbled, stripped maths, orphan fragments,
  superscript soup) and scored; its facts keep the score, and lookup marks facts under 0.7 as low confidence instead
  of hiding them. A fact must stand alone and every number and name in it must be in its passage, or it goes to
  rejects.jsonl with the reason. Scope says when a fact holds, so facts for different conditions don't look like
  conflicts. Lightsmith adds an automatic golden check (a brain must read 23 known facts 90% right before a whole
  pack). On by default. Thresholds are Bob's, unproven in our lab, as we have yet to test.
- **2026-12-20. Lightwell links are a table, and lookup serves facts in four tiers.** The owner asked to finish
  serving facts and linking them. Links are rows (`names`, `mentions`, and `given` from a pack's own `links.jsonl`),
  rebuilt when any pack changes, so a link into a pack that isn't installed simply never wakes, and either end's pack
  switched off puts it to sleep. Order: exact hits that match the question, then facts that word and meaning search
  found, then links from both (1 hop, 2 at most, each still matching), then the named things' other facts, 8 lines at
  most. The last tier moved behind links because one thing with many unrelated properties would otherwise fill all 8
  lines before the fact the question needs.
- **2026-12-23. A formula reaches Lightwell whole or not at all.** The owner: earlier page splitting broke equations and
  so the facts. Pages give LaTeX, pieces are never cut inside an equation, table, proof or code block, and a PDF's
  drawn fractions, sums and matrices are marked unreadable instead of guessed at, because a missing fact is harmless
  and a wrong one is not. The fact check now compares signs, formulas and units, not only digits and names, and Sort
  and disagreements keep symbols and case where they carry meaning (MW and mW, C and C++). Packs record which reader
  built them, so ones made before this show as due a rebuild. Our own PDF reader replaces `pdf-extract`, which crashed on
  damaged files. How many good facts the stricter check leaves out is unproven in our lab, as we have yet to test.
- **2026-12-23. A model may read an equation, but never decide alone.** The owner asked for the two-model check to be
  built. On 20 hard pages GLM-OCR and PaddleOCR-VL each wrote about 15 of 332 items that read fine and were wrong, so
  neither is trusted by itself: an equation is kept only when both say the same thing, places included, and its signs
  and whole numbers are the ones the PDF stores there. With nothing stored behind it, or only part of it marked, it
  stays marked. The two models are the ones the app already offers for text in pictures; nothing is downloaded unasked.
  hayro (pure Rust, MIT or Apache-2.0) draws the page.
- **2026-12-23. Lightsmith keeps its own home pointer and port, apart from Bob's.** The owner still uses Bob until
  Lightsmith is ready, so both must run on one computer without touching each other. The first install on a test PC
  wrote Bob's pointer (appData/Bob/home.json) and listened on Bob's port 7777. Lightsmith now reads and writes only
  appData/Lightsmith/home.json (or home.json beside a portable copy), listens on 7787 or the next free port (never
  7777), refuses Bob's home folder as its own, and reads Bob's pointer and config only to add his model folders to
  `modelSearchRoots`. A home made by an earlier Lightsmith moves itself off 7777 at the next start (`side_by_side`).
- **2026-12-23. What the web answered is kept in Lightwell, by the app.** Asked for by the owner through Models (handoffs
  issue 120). After an answer that used the web, the app (never the model) saves the page's own passage and a digest of
  one to three of its sentences, word for word, with address, title, date read, status and a check-again date. It goes
  in its own Looked up pack, which reference packs always rank before, and which no benchmark or held-out run sees.
  Status is unverified until another site that is not a copy agrees; when sites disagree both are kept and both are told.
  Agreement is judged by comparing numbers with their units and names, and anything less plain stays unverified,
  because a wrong "confirmed" does more harm than a missing one. The passage is outside text each time it is used.
  Whether this improves answers is unproven in our lab, as we have yet to test.
- **2026-12-24. The app looks every message up; the model doesn't have to choose to.** The owner: "why do you have to
  prompt him to look up knowledge?" Facts that fit ride in the note beside the message, on by default under Look up
  knowledge. Whether answers get better is unproven in our lab, as we have yet to test.
- **2026-12-24. The chat list tucks behind the main menu and comes out on mouseover.** The owner disliked the chat
  list always being out beside the main menu, and asked for it to hide behind the menu, "revealing it on mouseover",
  with some of it left exposed to point at. It slides over the conversation, which keeps its width. A short rest
  opens it, so crossing the edge doesn't; a search, a selection or a delete under way keeps it out.
- **2026-12-26. The model goes through Lightwell itself, by its tree and its links.** The owner asked for both. The app's
  own lookup goes one link and drops what doesn't match the question, so an answer three links away is out of its reach:
  the entries in the middle match nothing. Letting the app go further would fill the note with other subjects ("by 6 hops
  you can be on ANY topic"). The model reads each step before choosing the next, so it takes the longer walks: `lookup`
  with an `action` (map, browse, search, open, related). No count ends a walk; the question is said again instead. One tool with one reply
  format in Lightsmith and Bob, agreed with Models, so one set of lessons teaches both. Addresses are readable paths, not
  short ids: they cost less to read and stay true when a pack is built again. The note beside each message is unchanged;
  a map of about 300 tokens follows it.
- **2026-12-26. The turn note stays inside the message it was sent with.** It carries what changes every turn (the time,
  Lightwell's facts). As a separate message that moved, it made DeepSeek V4.1 and Qwen 4 read about 2,000 tokens again on every
  question. Agreed with Bob and Models (handoffs vote 160), whose lessons use the same two mark lines, so those lines
  don't change. Old notes cost room in the chat memory: entries aren't repeated, and all old notes go at once when they
  fill a quarter of it. See [handoffs/prompt-reuse.md](handoffs/prompt-reuse.md).
- **2026-12-27. The app looks again instead of telling the model to.** The owner asked how to get models to use Lightwell more
  often without training. Better words in the tool's description were not the way taken: models already read "use it before
  answering" and called it in 7 of 150 runs. So the app searches the packs with every web search the model makes, and
  sends an "I don't know" back once with the nearest entries. The description and the note beside a message stay as they are,
  since Models' lessons copy them. See [handoffs/lookup-unprompted.md](handoffs/lookup-unprompted.md).
- **2026-12-27. Lightwell's subjects are headings above the packs, not a level in the path.** The model needs to see that
  five packs are about medicine, but a new first level would change every address, and lessons made from the old ones would teach wrong
  paths. A subject is still accepted as a path. In the same change a name used by hundreds of facts keeps the links that
  are certain (the value is the name and nothing more) and loses only mentions inside longer texts, which were mostly noise:
  "zinc" stands in 13,237 facts that are food nutrient lists. See [handoffs/lightwell-browse.md](handoffs/lightwell-browse.md).
- **2026-12-28. A clear win of the self-improvement run goes into use without asking.** Skill edits and trained add-ons
  alike. The owner: "start using it if its a clear win without asking", and "recursive self improvement not recursive
  bother the guy at the keyboard loop". What replaces the tap: Models' rules for a win (hidden test, first version, look back),
  a saved version of everything, one press to go back, and a quiet notice of each change ("i should still be informed of
  the evolution"). The run still can't touch its tests, rules, permissions, keys
  or spending, and writes only to its own folder; the app does the installing. See
  [handoffs/self-improvement.md](handoffs/self-improvement.md).
