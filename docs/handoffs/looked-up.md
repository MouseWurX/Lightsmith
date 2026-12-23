# Handoff: remember what the web answered

Asked for by the owner through Models (handoffs issue 120, 23 Dec 2026): look a thing up once, then find it in Lightwell.

## Code map locations

- `crates/brain/src/looked_up.rs`: the whole rule set. `after_answer` saves, `section` and `instead_of_web` serve,
  `offline` stands in, `delete` and the two routes. Record: `<home>/knowledge/looked-up/entries.jsonl`.
- `crates/brain/src/library.rs` `change`: one piece in, changed or out of a pack's index, with no rebuild.
  `crates/brain/src/library_embed.rs` `follow`: the same for its meaning vectors.
- `crates/brain/src/agent/live.rs` `look_up`, `keep_looked_up`; `agent/web.rs` `Seen`, `read_once`.
- `crates/ui/src/looked_up.rs`: Settings, Tools, Looked-up pages. Switch: `rememberLookups` ("Remember what it looks up").

## How it works

1. `lookup` answers from the packs first; what was looked up before comes last, in its own marked section with its
   address, date and status. When nothing is found, the model is told to search the web if web search is on.
2. After the answer, a background thread picks the passage in each page read that the answer rests on, and one to three
   of its own sentences as the digest. No model takes part. If only search results were seen, the best one is read once.
3. A page is one entry. Each thing it was read for is a part with its own passage, date and status.
4. Check again: 7 days for prices, versions and news; 90 for jobs, laws and records; never for settled facts. Weather and
   the like is not saved. A due entry sends the model to the web, and is used with its date when the web is out of reach.
   Words a page hides (`mail_safe.rs` `shown_html`) are never read. A passage ends before the first sentence that speaks
   to an AI (`TO_AI`), since the order may go on; if the fact comes after it, nothing is saved.
5. Confirmed needs another site that is not a copy and does not lean on the first (`leans`: a link, its name, "according
   to"), with the same number or the same names, said plainly: every word between the thing and what is said of it must be
   one that changes nothing (`plainly_counts`, `plainly_names`). Numbers keep their sign, are converted between units, and
   may differ only where one is the other rounded (`near`). A plan, an average, a bound, a past figure, hearsay or a claim
   the next sentence takes back confirms nothing. A different number, or "by A" against "by B", makes both disputed, and
   so all that agree with either. Anything less plain stays unverified.

## Never saved

Guest chats, chats holding e-mail, jobs for another device, addresses on the home network or with a sign-in in them, addresses with a key in
them, shared documents, and anything while Lock my chats is on or another person is
signed in. The user's question is never written down. Benchmark and held-out runs do not see the pack.

## Where it stands

- Built on PR 192 (EmbeddingGemma's wording), so it merges after it.
- Models' 20 made-up cases (`crates/brain/tests/looked_up/cases.jsonl`, CC0) run in the unit tests, with answers written
  here from each first page. No false "confirmed", no planted order saved, 17 right in full. The three misses are the
  careful way round: dev-08 and dev-14 stay unverified where the case says disputed, and those two and dev-17 are
  checked again after 90 days where the case says never. The rules were adjusted on these cases, so they are no measure
  of how it does on new ones; Models keeps a separate test.
- Models then ran 42 cases of its own on bd6e374: 31 acceptable, five false "confirmed", four planted orders saved, two
  plain answers not saved. Each cause is fixed here with tests in other words (`close_or_borrowed_...`, `orders_to_an_ai_...`,
  `a_plain_answer_...`). Listing bad words was not enough: new cases written after each fix still found false
  "confirmed" (2 of 18, 2 of 14, 5 of 14), so the rule became the plain wording above. The two sets after that found 2 of
  14 new ones and 4 of 18, all since fixed. So a few odd wordings will still get through; Models' own rerun is the measure.
- The cost is more left "unverified" where two sites do agree ("Arlo Penn died at sea in 1871").
- Tried on real pages (arXiv, OpenStax, nodejs.org) with answers written by hand: four of five entries held the right
  sentence. A definition with no number or name in it is the weak spot: for "What is physics the study of", it
  kept a quiz's answer choices, wrong ones among them, unverified.
- Not yet checked in the app. Not tried with a real model.
- Unproven in our lab, as we have yet to test: how often the saved passage is the right one, and whether answers improve.
- The comparison with Bob's recorded turns runs with this off (Bob has no such thing); `live.rs` has its own test with it on.
- On a computer with no packs, `lookup` joins the tool list once the first page is saved, so the prompt is read again in
  full that once.

## Next step

The owner tries it: ask something that needs the web, ask it again in a new chat, then open Looked-up pages.
