# Handoff `lightsmith-2026-12-06`: from the old project to the Lightsmith project

The standing rules are in [AGENTS.md](../AGENTS.md); this file does not repeat them. It holds the state, the open work
and the handshake. Private details (device names, folder paths, money, old thread links) are in a separate file the
owner passes over by hand: `handoff-lightsmith-2026-12-06-private.md`.

## 1. Handshake (four steps; the owner retires old threads only when all four are ticked)

| Step | Who | What | Done |
|---|---|---|---|
| 1 | Old project | Wrote this file and the private file | yes, 2026-12-06 |
| 2 | Owner | Gave both to the Lightsmith project | |
| 3 | Lightsmith project | Read both; wrote its confirmation or questions in section 7 (a commit to this file) | |
| 4 | Old project + its coordinator | Answered section 7 and ticked this row | |

## 2. What the Lightsmith project owns

The app that replaces Bob: windows, chat, settings, the Rust brain (agent loop, tools, Lab front end), the Conductor,
plugins (with [MouseWurX/Lightsmith-plugins](https://github.com/MouseWurX/Lightsmith-plugins)), installers and releases.
The engine is the Lamplight project's; making model files is the Models project's.

**When Lightsmith replaces Bob** (the owner's plan of 1 Dec): nothing changes in Bob until Lightsmith beats Bob on the
same tests and can be downloaded. Then one last Bob update shows "Bob is now Lightsmith", links to it and imports
settings and chats. Bob then gets security fixes only, and its README is marked archived. Before that: plugins, the Rust
brain on by default, an installer, and a test on the owner's desktop and laptop.

## 3. State on 6 December 2026

- `main` builds and tests green on Windows, Mac and Linux. Preview pre-release `preview-483ec62` (zips for all three).
  The owner has it installed on the laptop but had not opened it as of 3 Dec.
- **Brain port (Node to Rust):** slices 1 to 5 merged (#10 to #16): settings, chats, engine launch, the agent loop
  (73 of 73 recorded turns match Bob byte for byte), all tools, the Lab's file jobs and plans, installs, routines, the
  Forge tab, rented brains. New groups are off by default. Plan and status: `brain/PORT.md`, `brain/src/agent/MAP.md`.
- **Staged, pushed, no PRs yet** (each needs a PR, a 3-system build and parity): `claude/port-slice6` (Lab job runner),
  `claude/port-brain-lab-run5` (on slice 6), `claude/port-brain-keepers` (routine runner, engine keeper),
  `claude/port-brain-setups` then `-setups2`, `claude/port-brain-tools` to `-tools4` (toolbox, web, an IPv6 home-address
  security fix), `claude/port-brain-net` to `-net3` (Bob-Net).
- **Open draft PRs:** #5 plugin system (catalog, install, update, remove; first four plugins); #18 Conductor memory
  ladder (sheds memory live instead of stopping the engine; pairs with Lamplight #45); #21 Conductor guess dial (MTP
  depth follows confidence; flat on the 27B, and MTP turned out no gain on Qwen 4 on the owner's card); #22 AGENTS.md,
  CONTRIBUTING, RELEASES.md runbook (this file builds on it).
- **Qwen 4 35B-A3B** is in the catalog with its own settings, thinking switch, and word table left on the drive (#20).
  Best known engine setup on the owner's desktop: expert cache 8000 MiB, no MTP, about 100 tok/s writing.
- **Open question for the owner:** merge Bob's history into this repo (no file changes) and move Bob's open issues here
  at launch, then archive Bob. Recommended over renaming Bob, which would break Bob's updater. Awaiting his pick.

## 4. Open work, in priority order

1. **Don't carry Bob's bugs over.** The owner's 4 Dec list, each to be fixed in Lightsmith (and checked by a person in
   the running app, per AGENTS.md):
   - With autonomy on, Bob still asks permission for nearly everything (commands, file writes).
   - Approval stop buttons stay red after approval and never turn grey; the chat fills with them.
   - The report bubble (agent or Patches) doesn't actually get bigger when clicked to expand.
   - Needless brain swaps in one-brain mode (for example a hand-off to a coding copy).
   - Chat memory: stops with "more than this brain can hold" instead of trimming old chat as it should; the agent talks
     itself near the limit. Context size must be **one plain setting** the owner can find. Try 128K on the desktop.
   - Much of the thinking shows outside the chat box.
   - The right pane still exists; it should be gone.
   - On Qwen 4, the agent said it had no folder-create tool ("couldn't find mkdir").
   - The status bar says the whole model is on the card when it isn't.
2. Land the staged brain-port slices (section 3), one at a time, through the 3-system build.
3. Merge #5 plugins; build an installer; turn the Rust brain on by default.
4. Test on the owner's desktop and laptop (speed, memory, that it is usable), then the switch-over plan in section 2.
5. #18 memory ladder: wire the hooks, run it on the desktop (needs the owner's go), then decide default.
6. Release tooling from RELEASES.md: `release.yml`, `[workspace.package]` version, `rust-toolchain.toml`.
7. A Lab the owner can run himself (making quants and cuts without an agent). The Models project builds the method; the
   screens are here. Bob draft PR #450 started a Lab Workbench in Bob; port the design, don't extend Bob.
8. Older: trim visible switches to about 55, a custom-instructions setting, rename the `bob-*` crates, a domain
   (lightsmith .com/.ai/.app/.dev are taken).

## 5. Where things are

- Rules: [AGENTS.md](../AGENTS.md). Design intent: [ARCHITECTURE.md](../ARCHITECTURE.md). Decisions:
  [docs/decisions.md](decisions.md). Releases: [RELEASES.md](../RELEASES.md). Moving from Bob:
  [docs/migrating-from-bob.md](migrating-from-bob.md).
- Every Bob setting and its new place: `ui/settings-catalog.json`, `pages/settings/routes.json`.
- Parity tests against Bob: `brain/tests/parity.rs` (needs a Bob checkout, `BOB_APP`, or the goldens in `tests/golden/`).

## 6. Lessons learned (don't repeat these)

- Tests passed while the owner couldn't use the feature (Bob's Lab, rentals). AGENTS.md's "done means a person checked
  it in the real app" is the fix: keep it.
- Windows path separators were the usual red build in the brain port: compare with the recorded machine answer, never skip.
- Bob grew options inside options. One plain setting per thing.

## 7. Confirmation from the Lightsmith project

_(Lightsmith project: write here what you understood, what you will do first, and any questions. Then the old project
answers and ticks step 4.)_
