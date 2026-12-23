# Handoff: Lightwell lookup and links

The owner's ask (20 Dec 2026): finish the system that serves Lightwell's facts to the model and the system that links
facts, working and on by default. Design (owner, 8 Dec 2026, see [knowledge-library.md](knowledge-library.md)):
SQLite for facts, the topic tree and links; tantivy stays for passages. Exact table hit first, then word and meaning
search, then links, 1 hop by default and 2 at most, a hop's fact must still match the question, about 5 to 10 fact
lines a question, exact hits first. Cross-links between packs wake only when both packs are installed.

## Code map locations

- `crates/brain/src/lightwell.rs` (row in [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md)): `relink`, `links_of`,
  `link_counts`, `facts_for`, `follow`, `search`, `get_status`.
- `crates/brain/src/knowledge.rs` `tool_answer`: how the model's `lookup` tool shows the lines.

## Where it stands

- **Links table** in `lightwell.db`, rebuilt whenever any facts pack or its `links.jsonl` changes (a stamp in table
  `meta`). Three kinds: `names` (a value is another thing's name), `mentions` (a value names a thing inside longer
  words; names under three characters, numbers and stop words never link), `given` (a pack's own
  `<pack>-facts/links.jsonl`, `{"from", "to", "why"}` a line, kept while the far end is missing and woken once a
  pack holding it is installed). Lookup skips a link when either end's pack is switched off.
- **Serving** (`facts_for`, called by `search`, which every lookup uses: the model's `lookup` tool, GET
  /api/knowledge, Lab challenge and dials runs): at most `MAX_FACTS` (8) lines, in this order: exact hits that match
  the question; facts that word and meaning search found in facts packs (so a question that never names the thing
  still reaches the table); linked facts from both, 1 hop (`HOPS`), each still matching the question; then the named
  things' other facts, so 30 unrelated properties of one thing never push out the answer. One change from the
  literal order: a named thing's facts that don't match the question come last instead of first. Passages from the
  other packs (up to `n`) follow; facts packs' own search hits are served only as fact lines, never twice.
- **The model sees** "From Lightwell (facts, best first):" with one line each, "(linked from X)" on linked lines and
  the source with its tree place, before "From the knowledge library:" passages.
- **Plugin facts once**: installed plugins' facts (TACCO's ships) are rows in packs `plugin-<id>` (the knowledge
  store thread's import). When Lightwell serves a ship's lines, the lookup tool leaves that ship's plugin shelf entry
  out, so the model gets it once.
- **Checking it**: GET /api/knowledge/lightwell gives `links` (waking now), `crossPack`, `nodeLinks` (the busiest
  links between tree nodes two levels deep), and with `?thing=Name` that thing's facts and links.
- On by default: lookup is on (`knowledgeLookup`), links and hops need no setting. No new setting.
- Tested with fakes: 9 lightwell tests (mentions, given links waking only with both packs on, order and cap, tool
  answer, word search reaching a fact without its name). Not checked in the app.

## Next step

- Check in the app with a real facts pack (techniques pack on npc, or TACCO's facts once the knowledge store thread
  imports plugin facts as `plugin-<id>` packs): ask a question that needs one hop and read the tool answer.
- Built on PR 116's branch (main merged, Bob PR 493 port, plugin facts import, 20 Dec); merge into it, then main.
- Not built: two-hop as a per-question choice (the model asking for more), a "creative" mode with longer hops (an
  idea, not approved).

## What failed

Nothing so far.
