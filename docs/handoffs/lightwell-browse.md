# Handoff: going through Lightwell by its tree and links

The owner asked for two things on 26 Dec 2026: that the model can follow the links between facts itself, step by step, and
that it can "see the whole tree of knowledge and access anything he wants too" without reading hundreds of thousands of
tokens. Both are actions of the one `lookup` tool. The words and look of the replies are shared with Bob (handoffs issue
156, with Models' three changes), since one set of lessons teaches both.

## Code map locations

- `crates/brain/src/lightwell_tree.rs`: the tree of every pack, its file, and what a path leads to.
- `crates/brain/src/lightwell_browse.rs`: the actions, a turn's walk along links (`Trail`), the map (`note`), and the
  shrinking of old replies (`shrink`).
- `crates/brain/src/agent/tools.rs` `lookup_tool`, `run_tools.rs` (the `lookup` arm), `live.rs` (the map in the turn note),
  `flow.rs` `shrink_lookups`.
- `crates/brain/examples/library_pack.rs`: `call` answers a lookup with no model, `note` shows the map.

## The tool

| `action` | Other arguments | Reply |
|---|---|---|
| left out | `query` | What it was before, then up to 5 links from what it found |
| `map` | `offset` | Every pack with its top branches, 20 packs a page |
| `browse` | `path`, `offset` | A branch's branches, then its items, 20 rows a page |
| `search` | `query`, `path` if inside a branch, `offset` | Items with their whole paths, 10 a page |
| `open` | `path`, `offset`, `query` to put matching facts first | A thing's facts, 8 a page; an article's opening passage and list of parts, then one passage a call. The first page ends with up to 5 links |
| `related` | `path`, `offset` | What is next to it in its branch, and its links both ways, 10 a page |

- An address is the readable path, `Pack > Branch > Item`. A bare name works when one item has it. A path that isn't there
  gives the nearest branch that is.
- Pages end `(More: call again with offset N.)`; past the end is `No more (after the first N).`
- The map goes beside each message by itself, late in the turn note so the prompt cache holds: 1,200 characters at most, not
  for small talk, a guest, or with no pack on.
- The two newest lookup replies stay whole. Once the older ones pass 7,000 characters together, each becomes a line such as
  `(Looked at A > B, offset 20. The same call shows it again.)`, and the repeat guard lets the same call run again.
- Links: 4 at most from where the walk began ("by 6 hops you can be on ANY topic", the owner, 8 Dec 2026); a search or a
  branch begins again. Links that fit the user's question come first, and an item two or more links away with nothing of
  the question in it says so.

## A pack's tree

`<pack>/tree.jsonl`, all keys but `path` and `thing` optional:

    {"path": "Elements > Metals", "about": "metals and alloys", "order": 1}
    {"thing": "Iron", "id": "wp-14734", "path": "Elements > Metals", "also": ["Materials"], "summary": "a common metal"}

`id` is for articles: its passages are `<id>-0`, `<id>-1` and so on with no gap. When every line for a thing in a
pack of articles has an `id`, the passages aren't read, so an article the file leaves out is only found by words. Otherwise
what the file leaves out goes under Other, a line for a thing the pack doesn't
have is dropped, and levels past the fifth are folded into it. Without the file, facts sort by the places they carry and
passages by their topic and the "Book > Chapter" of their titles.

The tree is `lightwell-tree.db` beside `lightwell.db`: built in the background when a pack is new or changed, safe to delete.

## Measured

On 9 packs of 1.15 million facts and 290,000 things, 4 cores, a build at optimisation level 1: the tree took 5.6 s once
(75 MB), then the map 1 to 2 ms, a branch 1 to 3 ms, opening a thing 22 ms, a search 4 to 71 ms.

## What is left

- Not yet checked in the app.
- That a model finds things faster or more often this way is unproven in our lab, as we have yet to test it on more than the
  cases above. Models' lessons are to teach it.
- `links.jsonl` counts only in packs of facts. An article's links are the names in its text that other articles are titled
  with.
- A tree for 274,114 Wikipedia articles (Models) hasn't been read here yet.
- From a check on a real computer the same day (18 packs, 10 of 12 questions right): a question that said "in Lightwell"
  got nothing, since no passage has that word (fixed here). A question that names a fact's source, "Army automotive manual
  thermostat rating" for a fact from Army TM 9-8000, still can: the fit check (`library.rs` `Asked::covered`) counts the
  source's words as missing. Next step: leave words that only the source has out of that count, measured on the
  questions in [meaning-search.md](meaning-search.md) first.
