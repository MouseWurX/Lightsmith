# crates/brain/skills: the built-in skills

Short guides on how to work on one kind of job. No facts (those go through lookup). Read by `../src/skills.rs`, which
builds them into the brain; off until Settings, Tools, "Skills" is on. Handoff:
[docs/handoffs/skills.md](../../../docs/handoffs/skills.md).

## File format

    ---
    name: math            (what /math and use_skill call it: a-z, 0-9 and -)
    also: lean            (optional: other names /name takes, comma separated)
    title: Math and Lean proofs
    job: tinker           (optional: the job it loads with by itself; none means the model picks it)
    description: One line on what it is for (the model sees this line when it picks)
    ---
    The guide, as short bullet points addressed to the model ("you").

A file of the same `name` in the `skills` folder of Lightsmith's home (beside `plugins`) replaces a built-in one; a new
name adds one. Files over 64 KB are skipped; a guide is cut at 6000 characters.

## Job skills (load by themselves)

| File | Name | Job | Runs in the Rust brain today |
|---|---|---|---|
| `chat.md` | chat | bob (the chat) | yes: in the turn note |
| `review.md` | review | reviewer | yes: at the end of the reviewer's job (High, Max) |
| `housekeeping.md` | housekeeping | housekeeping | yes: after the note-taker line |
| `routine.md` | routine | a routine's "Ask the brain" step | yes: after the step's own line |
| `extract-facts.md` | extract-facts | the Library's Pull out facts (`library_facts.rs`) | yes: the rules in every passage's prompt (built-in one when skills are off) |
| `coding.md` | coding | tinker | not yet: that job's own brain isn't ported |
| `research.md` | research | scout | not yet |
| `spreadsheets.md` | spreadsheets | ledger | not yet |
| `pictures.md` | pictures | painter | not yet |
| `seeing.md` | seeing | eyes | not yet |

Any of them can also be asked for with `/name`.

## Topic skills (the model picks, or `/name`)

| File | Name | For |
|---|---|---|
| `math.md` | math (also lean) | Proofs Lean checks, "disprove it", careful calculation |
| `physics.md` | physics | Physics problems, including quantum mechanics |
| `chemistry.md` | chemistry | Reactions, stoichiometry, mechanisms, safety |
| `biology.md` | biology | Living systems, evidence and its limits |
| `engineering.md` | engineering | Requirements, estimates, safety margins, trade-offs |
| `model-work.md` | model-work | Cutting, quantizing, merging and architecture with the Lab |
| `walk-through.md` | walk-through (also walk, wizard) | Steps only a person can do, on the walk-through card (`../src/agent/walk.rs`). From Bob's `wizard` skill; its shape is from Matt Pocock's wizard skill (MIT, github.com/mattpocock/skills) |
