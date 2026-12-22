# Handoff: lookup and the Star Citizen knowledge base

the owner's ask (Dec 2026): one of Lightsmith's first knowledge bases, Star Citizen facts that ship only with the TACCO
plugin, as an add-on where our models are weak. Facts go through lookup, never training (training lives in the
separate Models project). Later he added: the same lookup should search older chat history ("what did we decide last
week"), bringing back small pieces near the end of the prompt so the engine's cache stays intact.

## What is built

- **Manifest key** `knowledge` (crates/core/src/plugins.rs): up to 8 `.jsonl` files inside the plugin folder.
- **Lookup** (crates/brain/src/knowledge.rs): BM25 keyword search, no extra model. Three sources: installed plugins' fact
  files, Topics (inn/bob/topics.json), and the older part of every chat (sessions/<id>.older.json). Locked chat files
  are skipped. Shelves are kept in memory until a file's size or time changes.
- **Route** GET /api/knowledge?q=&plugin=&n= in route group `knowledge` (off until switched on, like every group).
  Plugin facts only; it is how a TACCO page or callout can ask.
- **Model tool** `lookup`: added last in the tool list only when settings.json has `"knowledgeLookup": true` and
  there is something to search. Off by default, so a default home's requests and the parity recordings are unchanged.
  Its answer is a tool result (end of the conversation): at most 5 facts and 3 past pieces, each cut short.
- **Facts**: crates/pages/plugins/catalog/star-citizen/knowledge/ships.jsonl, 217 ships and ground vehicles, patch 4.10.3,
  written in our own words from the Star Citizen Wiki API's numbers (crates/pages/plugins/tools/sc-knowledge.py). Reward
  copies (Wikelo, PYAM) and entries with no production status are left out. TACCO goes to 0.4.0.

## Sources and licences

- Star Citizen Wiki API (api.star-citizen.wiki), read Dec 7, 2026 through the browser on the owner's computer (the cloud
  can't reach it). Numbers come from the game's files; the text is ours. Credited in plugin.json and the script.
- Not yet confirmed: the API's own terms of use. Check before the plugins-repo mirror.
- erkul.games (the owner's suggestion for per-patch speeds): closed site with no public API that we know of. Speeds per
  patch already come from the wiki API. Not used.
- Also suggested by the owner, not used yet, terms unchecked: Cornerstone (cstone.space, item stats and shops), SC Crafter
  (crafting and resources), SCMDB (scmdb.net, missions). All of them datamine the game files.
- Proposed, not approved: read the same data from the player's own install (Data.p4k) with open-source extractors
  (unp4k and unforge, scdatatools, the Star Citizen Wiki's scunpacked, scdatadumper), so facts always match the
  installed patch, with the sites for cross-checking. Licences unchecked, untested. Needs the owner's go.

## Cross-check: game install against the wiki (Dec 7, 2026)

Squeak's rule: pull data from his install when the game updates, and parse the sites, verifying one against the
other. crates/pages/plugins/tools/sc-install/ does the install side (read-only; scdatatools 1.0.4 can't read 4.10 files, so
`dcb_v8.py` reads the DataCore and checks it parsed to the last byte). First run on the desktop: game 4.10.201.48085
(change 13220821, built Nov 18) against wiki 4.10.3-LIVE (change 13165946), so the install is a slightly newer build.

| Field | Same (within 1%) | Reading |
|---|---|---|
| SCM and top speed, crew minimum | 262/262 | Trust both |
| Cargo, quantum fuel | 258/262 | Nomad, 135c, F7C Mk II and 890 Jump read 0 or low from the install (cargo modules); Caterpillar and Ironclad fuel differ by 1 SCU, likely the newer build |
| Hydrogen | 253/262 | Caterpillar, Ironclad, Constellations 0.6 to 2 SCU more in the install, likely the newer build |
| Hull | 228/262 | The install sums every part's health; counting differs, not fixed |
| Shields | 221/262 | The install sums every shield generator (2 or 3 times the wiki); counting differs |
| Length | 209/262 | The install's numbers look like length and beam swapped on some ships (C2: 70 against 94) |

So: the fact file keeps the wiki's numbers. Speeds, crew, cargo and fuel are confirmed by the install; hull, shields
and size need the reader fixed before the install can check them. Re-run after each patch on the computer with the
game: `python sc_install_rows.py [game folder]`, fetch the wiki to wiki.json, then `python compare.py`.

## Weak-spot quiz: first result (Dec 8, 2026, npc)

Qwen4-35B-A3B Uncensored IQ4_XS on Lamplight, 16K context, effort low, no answer cap; 813 s for 200 answers, median
1.4 s each. The lookup put the right fact in its top 5 for 100/100.

| | Right |
|---|---|
| Alone | 12/100 (6 as first graded, before number words were accepted; two answers thought past 2 minutes and filled the context without answering) |
| With lookup | 100/100 (95 as first graded: 4 crew answers written in words, now accepted, and the Hurricane "one pilot" answer, which is right because one pilot can fly any ship) |

So the model barely knows ship numbers on its own, and lookup fixes almost all of it. That is the gain the rules ask
for before a feature may be on.

## Weak-spot quiz (how to run)

crates/pages/plugins/tools/sc-quiz/: 100 questions (maker, cargo, SCM and top speed, full crew, quantum fuel; about 17
each), seeded from ships.jsonl. The keyword lookup puts the right fact in its top 5 for all 100 (checked here). To
run: start Lightsmith so its engine launcher has the model loaded in Lamplight, then
`python run_quiz.py http://127.0.0.1:<port> <model> quiz.jsonl ships.jsonl results.jsonl`. It prints the score
alone and with lookup per kind. On npc it goes through the npc job queue (the device-steps thread), not a side run.

## Not done yet (next steps)

1. **Mirror to MouseWurX/lightsmith-plugins only after a release that reads `knowledge`.** Released apps refuse
   unknown manifest keys, so TACCO 0.4.0 would fail to install on them.
2. **Fix the install reader** for shields, hull and length (see the cross-check above).
3. **More sources** (erkul, cstone, SC Crafter, SCMDB) only after their terms are checked.
4. **TACCO wiring**: the TACCO thread calls GET /api/knowledge from its page (for example, the current ship's facts).
5. Refresh facts after each patch: `python3 crates/pages/plugins/tools/sc-knowledge.py --live <out>` where the internet
   reaches the API, then `lightsmith-make-catalog`.

## Checked

- Unit tests in knowledge.rs and crates/core/src/plugins.rs (ranking, bad lines, change pick-up, tool on and off, older chat,
  topics, locked files).
- Not yet checked in the app.

## On by default with the plugin (Dec 8, 2026)

- The lookup tool reaches the model whenever an installed plugin ships facts. No switch is needed for TACCO's ships.
- The `knowledgeLookup` setting adds the knowledge library, Topics and older chat on top of plugin facts.
- Quiz with lookup (Qwen4-35B-A3B, low effort): 100/100. Alone: 12/100. The Hurricane answer ("one pilot") was first graded wrong, but it was right.
- Crew numbers are the full crew, the count that fills every seat. In Star Citizen a single pilot can fly any ship (owner, Dec 8). Facts now say "Full crew: N. A single pilot can fly it."
- Next: fix the install reader's shields, hull and length counting. The quiz grader can match a number word inside a phrase like "two-seat", so check close calls by hand.
- Not yet checked in the app.

## Code map

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md) "Lookup"
- [crates/pages/plugins/MAP.md](../../crates/pages/plugins/MAP.md) "Knowledge files"
- crates/core/src/plugins.rs header comment
