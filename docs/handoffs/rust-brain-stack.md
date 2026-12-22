# Rust brain slice stack (Dec 21, 2026)

One branch that merges the Rust brain slice pull requests in order, so they land together instead of queueing 19
separate builds. Each slice keeps its own handoff file; this one records only how the slices were put together.

## Code map

- `crates/brain/src/agent/` ([MAP.md](../../crates/brain/src/agent/MAP.md)): flow.rs, live.rs, mod.rs `check_settings`, secret_box use.
- `crates/brain/src/engine/` (args.rs, server.rs): built-in graphics (apu_fit.rs) beside GUPPI's step fit (step_fit.rs).
- `crates/brain/src/` ([MAP.md](../../crates/brain/src/MAP.md)), [PORT.md](../../crates/brain/PORT.md).

## What is in it

Merged from main at 47a3bdf, in this order: 140, 147, 148, 149, 150, 151, 152, 153, 154, 155, 156, 157, 158, 159, 160,
161, 162, 163, 164 (each at its head on Dec 21, about 12:20 UTC). None was left out.

## Conflicts settled by hand (where two slices changed the same thing)

- Low effort's chat memory: `flow::session_low_ctx(cfg, model)` (slice 164, sessions) now falls back to
  `low_ctx_for` (slice 3, the long coder's long memory) in the Normal session. A size picked by hand still wins
  (`picked_ctx`), then the brain file's own length caps it (`fit_ctx`).
- `run_on`: a later part of a job whose ask is no longer the last message starts as a first run (slice 3) and the
  session switch note (slice 164) still applies; the old refusal is gone.
- Tool groups: Quick follow-ups keep the chat's steady groups (161), then groups matched by meaning are added (164).
- The repeat guard inside a helper (148) keeps the loop helpers' "hint" switch (147).
- Engine start: on built-in graphics the apu_fit path runs (out of memory steps the share down); otherwise GUPPI's
  step fit runs (153). The builder no longer refuses either, nor Hot experts (153 lifted that refusal).
- `secret_box::save_key` keeps the typed refusals (`KeyNotSaved`, slice 152); `save_key_cfg` reads `lockSecrets`
  and returns the refusal in words for `Brain::save_key` (slice 155). `box_label` is `keeper_label`.
- `lab_survey::Turn` keeps both `up` (thumbs, Lab) and `at` (time, Bring in chats).
- `Call` keeps `origin`, `hook_key` and `file_name`.
- `check_settings` refusals: a refusal stays only where no slice ported it.

## Second stack (PR 172 area, Dec 21)

Merged from main at 1ad0fc5, in order: 166 (Mesh rename, 932ca96), 167 (More tools keys, 2e04792), 168 (Best
answers, 750779d), 169 (Quick on CPU, e7a396f), 170 (Qwen presets by hand, 13da91a), 171 (switch-over, Node out,
01e3c97). Each thread ran its own verify on that head. Conflicts: crates/brain/tests/prompts/cases.json (key merge) and
crates/app/src/host.rs, where 171 removes the Node launch code that 166 only re-worded (171's removal kept).

## Where it stands

See the pull request for the test run. Not yet checked in the app.

## Next

The parity thread rebases the switch-over and unhobble commits on main once this lands. A commit pushed to a slice
branch after the stack was taken is not in it and needs its own pull request on top of main.
