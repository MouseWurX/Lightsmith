# Skills: short how-to-work guides the harness loads when a job needs them

Asked by the owner on Dec 7, 2026 ("scope and do"). Branch `claude/project-thread-d7u5f3`.

## Scope

A skill is a short Markdown file that says **how to work** on a kind of job: how to review, how to write a proof that
Lean checks, how to cite sources. It holds no facts (facts go through lookup) and needs no training: it works with
every model and can be edited at any time.

- **One switch.** Settings, Tools, "Skills" (`skills` in settings.json), off by default (AGENTS.md: new things stay off
  until a test shows a gain). The old tool-packs switch (`hands.packs.on`) was also labelled "Skills"; it is now "Tool
  packs", so the two don't share a name.
- **Three ways a skill loads:**
  1. **By job, automatically.** Each job's own skill loads whenever that job runs: the chat (`bob`), the reviewer copy
     (`reviewer`), housekeeping (`housekeeping`) and a routine's "Ask the brain" step (`routine`). The skills for
     tinker, scout, ledger, painter and eyes are written now and load once those jobs run in the Rust brain (today
     they are refused as "a brain in a slot other than the main one").
  2. **The model picks.** Topic skills (math, sciences, model work) are listed one line each in a `use_skill` tool, last
     in the tool list. The model calls it when it decides it needs one; the skill text comes back as the tool result.
     The app never guesses which skill applies (no app-written hints).
  3. **You ask for it.** A message that starts with `/name` (for example `/lean`) loads that skill for the chat: it goes
     in as a hidden note right after your message and stays in the saved chat.
- **Prompt cache.** Nothing goes into the system prompt. The chat's job skill rides in the turn note (just before your
  latest message, which changes every turn anyway); a picked skill is a tool result and a forced one a hidden note,
  both added at the end and then kept, so the start of the prompt stays byte for byte the same. The reviewer's skill
  goes at the end of its job message; housekeeping's and a routine's at the end of their short system prompt (two
  messages, no cache to keep).
- **Your own skills.** Built-in skills ship in `crates/brain/skills/`. A `.md` file in the `skills` folder of Lightsmith's home (beside `plugins`) with the same
  `name` replaces a built-in one; a new name adds one.
- **Thinking.** No change to the request body: Qwen 4 still sends `reasoning_effort` on every step (PR 55); loading a
  skill is a doing step, so it doesn't think.

Not in this change (ask first): a Skills page to view or edit them in the app, skills from plugins, slash-command
suggestions in the chat box, training anything.

## Code map

- `crates/brain/skills/*.md`: the built-in skills; `crates/brain/skills/MAP.md` lists them and the file format.
- `crates/brain/src/skills.rs`: reading skills, the switch, the `use_skill` tool and its answer, `/name`, the job notes.
- `crates/brain/src/agent/tools.rs` `front_desk_tools`: `use_skill` goes last, after `lookup`.
- `crates/brain/src/agent/run_tools.rs`: runs `use_skill` (look-only); `agent/handoff.rs` marks it read-only.
- `crates/brain/src/agent/flow.rs`: the chat's job skill in the turn note, `/name`, the reviewer's skill.
- `crates/brain/src/hk_brain.rs`, `crates/brain/src/routine_run.rs`: housekeeping's and the routine step's skill.
- `crates/brain/src/config.rs` (`LIGHTSMITH_KEYS`), `crates/brain/src/settings_write.rs`, `crates/ui/settings-catalog.json`,
  `crates/pages/settings/routes.json`: the switch.
- Maps updated: `crates/brain/src/MAP.md`, `crates/brain/src/agent/MAP.md`.

## State

Built and tested; not yet checked in the app.

Tested here:
- `crates/brain/src/skills.rs` unit tests: every built-in skill parses with a unique name, no emoji, under 2500 characters;
  each job has its skill and the topics none; nothing loads while off; the tool lists the topic skills and answers;
  `/name` only at the start and only for a real skill; your own file replaces or adds one; `use_skill` runs look-only
  and the call check finds its schema.
- `crates/brain/tests/prompts.rs` `skills_load_by_job_by_the_models_pick_and_by_slash_name_without_touching_the_system_prompt`:
  a Low turn with skills on sends the same system prompt as with them off, carries the chat skill in the turn note,
  lists `use_skill` last at every step and gets its answer back as a tool result; `/math` adds the hidden note; a High
  turn's reviewer job ends with the review skill.
- Every recorded parity case still passes with skills off (the default), so a default home's requests are unchanged.

Found on the way: the call check (`tools::schema_for`) only knew Bob's tools, so a `lookup` call from the model would
have been refused as "not one of Bob's tools". It now knows Lightsmith's own tools too.

Needs the owner: turn Skills on in the real app and try a chat, `/math`, a High job (the review), and a question that
should make the model pick `physics`. Whether skills help a given model is unproven in our lab, as we have yet to
test; the Lab quiz is the place to measure it.

Next steps (ask first): a Skills page to read and edit skills in the app; plugins shipping skills; `/` suggestions in
the chat box; wiring the tinker, scout, ledger, painter and eyes skills when those jobs run in the Rust brain.
