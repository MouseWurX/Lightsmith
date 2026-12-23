# Handoff: outside knowledge bases in Lightwell

The owner's ask (22 Dec 2026): carry four outside knowledge bases over into Lightwell: UniProt Swiss-Prot (proteins),
MeSH (medical terms), ChEBI (chemicals) and USDA FoodData Central (foods). He named no sizes, so the smaller sets went
in first: human and common lab species proteins, hand-checked chemicals only, no branded foods.

## Code map locations

- `crates/brain/tools/knowledge-bases/`: `sources.txt`, `fetch.py`, `knowledge_bases.py`, `test_knowledge_bases.py`.
- `crates/brain/src/facts_import.rs`: indexes a facts pack that has none, called by `lightwell::sync`.
- `crates/brain/src/library.rs` `build_keeping`, `search`; `crates/brain/src/lightwell.rs` `relink`, `rows_of_hits`,
  `facts_for`.

## Making the packs again

    python3 -I fetch.py <downloads>
    python3 -I knowledge_bases.py uniprot <downloads>/uniprot <library>     (then mesh, chebi, usda)

`<library>` is Lightsmith's knowledge folder (`<home>/knowledge`). Python 3.9 or later, nothing to install, any system.

| Pack | Facts | Source and licence |
|---|---|---|
| `uniprot-facts` | 598,620 | Swiss-Prot release 2026_04, nine species, CC BY 4.0 |
| `mesh-facts` | 95,072 | MeSH 2026, branches A to G, public domain |
| `chebi-facts` | 401,380 | ChEBI of 17 Dec 2026, 3-star entries, CC BY 4.0 |
| `usda-food-facts` | 53,727 | Foundation Foods Oct 2026, SR Legacy 2018, FNDDS Oct 2024, CC0 |

## How facts are made

- No model reads anything. Each fact is copied from a field, with what limits it in the scope: species, "per 100 g",
  the isoform, "inferred, not shown by experiment" (when UniProt's evidence codes hold no experiment).
- Values that share a thing, property and scope are joined into one fact, because Lightwell reads two rows with the same
  three as a disagreement. A list that is cut says "15 of 40 shown"; text stops at the end of a sentence.
- A human protein has its plain name ("Insulin"), others carry the species ("Insulin (mouse)"). A gene's name carries
  the word gene ("CAT gene"), or CAT and REST would answer to everyday words.
- ChEBI's own formula is wrong for some isotope-labelled entries (caffeine-d9 is given 17 carbons). An entry whose
  formula contradicts its structure, or that holds heavy hydrogen, gets no formula, mass, charge or SMILES.

## Checked

- UniProt: length, mass and genes of all 20,429 human proteins against a separate table from UniProt: 61,139 values,
  0 different. A sample of facts from every pack found word for word in its source entry.
- USDA: 240,325 nutrient amounts against the raw tables, 0 wrong.
- Not checked: whether the sources themselves are right, and the packs in the running app.

## What the size showed

- First sync of all four packs takes 100 to 130 seconds and 0.9 GB of memory in the cloud container (4 cores); after
  that a lookup takes 3 to 50 ms. The first question after adding the packs waits for that sync.
- "How much protein is in whole milk" took 4.5 seconds, because thousands of facts mention "protein". `relink` no longer
  links to a name more than `HUB` (300) facts use.
- Unrelated questions pulled in facts on one shared word. Search now leaves stop words out, and a found fact must share
  two words with a question of three or more; facts sharing more words come first, and three lines are kept for the named
  thing's own facts, its definition or function first. Name such a property "definition ...", not "medical definition".

## What failed

- MeSH 2027 was listed on NLM's site on 23 Dec 2026, but its files led to a "bad URL" page, so this is MeSH 2026.

## Where it stands

PR 182 holds this and the equation and facts fix (PR 181, [lightwell-reader.md](lightwell-reader.md)).

Next step: put the four packs in `<home>/knowledge` on a Windows machine with this version, ask a few real questions,
and check the answers in the app. The packs are kept outside the repository; make them again with the scripts above.
