# Handoff `lightsmith-2026-12-06`: from the old project to the Lightsmith project

The standing rules are in [AGENTS.md](../AGENTS.md); this file does not repeat them. It holds the state, the open work
and the handshake. Private details (device names, folder paths, money, old thread links) are in a separate file the
owner passes over by hand: `handoff-lightsmith-2026-12-06-private.md`.

## 1. Handshake (four steps; the owner retires old threads only when all four are ticked)

| Step | Who | What | Done |
|---|---|---|---|
| 1 | Old project | Wrote this file and the private file | yes, 2026-12-06 |
| 2 | Owner | Gave both to the Lightsmith project | yes, 2026-12-06 |
| 3 | Lightsmith project | Read both; wrote its confirmation or questions in section 7 (a commit to this file) | yes, 2026-12-06 |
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
- **Bob's history: decided** (the owner, 6 Dec). Bob's main (865 commits) is merged into PR #22's branch with
  `git merge -s ours` (no file changes). **PR #22 must be merged with "Create a merge commit"**; squash or rebase drops
  the history. Merge #22 first, then this PR (#26). At launch: move Bob's open issues here and archive Bob with a link.
  Bob is not renamed (that would break Bob's update check).
- **Branch rule on main:** the owner made it (no bypass, no force-push) but its required-checks list is empty, so it
  gates nothing yet. He must edit the rule and add the three checks: "build (windows-latest, windows-x64, .exe)",
  "build (macos-latest, mac-arm64)", "build (ubuntu-latest, linux-x64)". Cloud agents can't set branch protection.
- Good first issues: #23 rust-toolchain.toml, #24 one workspace version, #25 Mac Info.plist version from Cargo.toml.

## 4. Open work, in priority order

0. **The owner's usability bar** (6 Dec: "I don't even want to use Bob, he's such an inconvenience"): every account is
   a key pasted once in Settings (never "add an environment variable"), kept locked; a chat head with a key opens its
   own chat with that company's model; only truly dangerous acts ask; Settings is one list (no Simple/Advanced, no
   cards that open folds); adding an agent turns agents on. **Decided:** chatting on his own API key (Claude, OpenAI,
   Gemini) has one guard, a monthly dollar limit beside the key (default $20), and no approval cards. Rented machines
   keep their caps and cards.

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
   - "Add a brain from a file" picker is broken (being reproduced in Bob).
   Root causes found in Bob (Bob PR #449), to design out here:
   - Outside text (read_file contents) overrode Autonomy: the cause of "asks for everything" (119 cards on 4 Dec).
   - Chat memory: one Size setting next to the chat meter, up to the model's native maximum (Qwen 4: 1M); the default
     is the biggest that fits; drop the oldest messages instead of stopping.
   - Windows: built-ins (mkdir, start, type) and .cmd shims (npm, npx) need cmd.exe. Parse Qwen 4's XML tool calls.
   - edit_file must match across CRLF and trailing spaces (232 failures in graded runs).
   - One "No" covers one step only. `git stash` is not "sending code out".
   - A pasted key must be found again (Bob's Windows key cache fell back wrongly and showed "No key yet").
   - Skills only where graded runs show failures, none where the agent does well, and short.
   - Lessons and held-out tests never cross: "Save as a lesson" and "Save as a test" are separate and refuse each other.
2. Land the staged brain-port slices (section 3), one at a time, through the 3-system build.
3. Merge #5 plugins; build an installer; turn the Rust brain on by default.
4. Test on the owner's desktop and laptop (speed, memory, that it is usable), then the switch-over plan in section 2.
5. #18 memory ladder: wire the hooks, run it on the desktop (needs the owner's go), then decide default.
6. Release tooling from RELEASES.md: `release.yml`, `[workspace.package]` version, `rust-toolchain.toml`.
7. The Lab the owner can run himself (quants and cuts without an agent). Bob draft PR #450 holds the Lab Workbench,
   rented quants and cuts, the rental chat that makes lessons, merge methods, and the parent council's start. The
   Models project owns the methods; the screens come here. Port the design when Lightsmith replaces Bob; don't extend Bob.
8. Quick cube: save the view and zoom between runs (`View::to_array` and `zoom`); promised, not done.
9. #21 guess dial: sets `LLAMA_SPEC_WIDTH=auto` only when the Conductor is on and a guesser is loaded (a hand-set value
   wins); needs Lamplight 0224 (in `lamplight-next`, Lamplight 48). The Conductor already drops the MTP head, so it
   mostly affects drafters.
10. Older: switch the kit's bob_ref to main after Bob #426 merges; trim visible switches to about 55, a custom-instructions setting, rename the `bob-*` crates, a domain
   (lightsmith .com/.ai/.app/.dev are taken).

## 5. Decisions and facts worth keeping

- **Quick cube** (`quick/src/cube.rs`, `cube/logic.rs`), the owner's decisions: the cube alone is the lantern (no cage,
  ring, chain or foot); lit experts are see-through (LIT_GLASS 0.25, top face +0.1), lit only while picked, no trail;
  drag left/right spins it, up/down tips it, the wheel zooms 0.5 to 3; one click opens the menu with "Turn and zoom by
  hand" (off by default, or `BOB_QUICK_CUBE_TURN=1`) and "Reset fNRI Orientation" (his wording); no double-click reset.
  CPU cost: 0 at rest, ~10% of a core while words stream, ~7% turning (Bob's cube used 1.1 to 1.9 cores).
- **Releases:** agents get a 403 creating releases. Dispatch `kit.yml` with `preview=true`; it publishes
  `preview-<sha>` only when every kit's tests pass. Releases need the owner's go.
- **Claude through the native Messages API** (as Bob's `app/src/anthropic-chat.js` does): adaptive thinking with summary
  display, effort from the app's effort, never replay thinking blocks (the history isn't append-only). Prices used
  6 Dec: Opus 5.5 $4/$20, Sonnet 5.5 $2/$10, Haiku 5.5 $0.10/$0.50 per 1M tokens; recheck before showing costs.
- **CI:** the macOS arm64 runner sometimes never starts ("not acquired by Runner"): capacity, re-run once. The parity
  mask knows three forms of the home folder (backslash, JSON-escaped, and "/" for "\"); fix the mask, not the brain,
  unless Bob itself differs. `cargo fmt --check` flags most files until one formatting pass.
- FUNDING.yml's Sponsor button shows only after MouseWurX joins GitHub Sponsors. Lightsmith is native Rust, not Tauri
  (Bob Light was the Tauri trial). Code signing (SignPath) needs more public visibility before reapplying.
- The dissertation (Models project, Bob repo `app/docs/dissertation/`) records the project's results.

## 5b. Where things are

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

### Confirmation (Lightsmith project, 6 Dec)

Read both files. Understood: Lightsmith replaces Bob only once it beats Bob on the same tests and can be downloaded;
nothing changes in Bob before that. Rules come from AGENTS.md and the private file (GPU lock on the desktop, no GitHub
push or fetch from the desktop, no work on other projects' repos, every test cleans up after itself).

The owner's picks on questions 5, 8 and 9:

- 5: yes. #22, #5, #21 and #18 are marked ready and merge once their checks pass (#22 with a merge commit, to keep
  Bob's history). #18 still waits for the owner's go before any desktop run.
- 8: yes. Lightsmith-plugins is attached to the Lightsmith project.
- 9: both are Lightsmith's: the alt-codes tray app and the Star Citizen plugin (TACCO), after the Bob bug list and the
  staged slices.

What I do first: land the four PRs above, then Bob's Dec 4 bug list (section 4, item 1), then the staged slices one at a
time through the 3-system build. No questions left.

### Questions from the Lightsmith project (6 Dec) and the old project's answers

1. Bob's repo: yes. Bob's history is already merged into PR #22's branch (merge #22 with "Create a merge commit").
   Moving Bob's open issues here and archiving Bob happen at launch, with the owner's OK. Bob is not renamed.
2. Order: yes. Bob's Dec 4 bugs first (section 4, item 1), then the staged slices one at a time.
3. Testing: you may test on the owner's desktop (take the GPU lock first, see the private file) or the laptop. The owner
   does the final check in the real app; until then the PR says "not yet checked in the app".
4. Context size: one plain setting, next to the chat meter, defaulting to the largest size that fits the machine. Qwen 4
   goes up to 1M (its chat memory is about 2.9 MiB per 1K tokens at q8_0); the desktop numbers come from the Lamplight
   project's context runs. Drop the oldest messages instead of stopping.
5. Marking #22, #5, #21, #18 ready and merging: the owner decides (asked). #18 also needs his go before a desktop run.
6. Yes: write your confirmation in this section as a commit on PR #26's branch. The old project watches PR #26 and answers here.
7. Nothing is rented now. Rentals belong to the Models project; Lightsmith only shows them.
8. Lightsmith-plugins attached to this project: the owner decides (asked).
9. The alt-codes tray app and the Star Citizen plugin (TACCO): the owner decides (asked).
