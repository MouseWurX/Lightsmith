# Handoff: Everyday plugin

Bob parity workstream 11 (docs/parity.md). Pull requests: Lightsmith #36 (branch `claude/project-thread-pwo03b`) and
MouseWurX/Lightsmith-plugins #2 (the catalog copy).

## Code map locations

- `pages/plugins/MAP.md`, rows `src/views/everyday.rs` and `everyday_state.rs`, and section "Everyday": the view, its state and the calls it makes.
- `pages/plugins/MAP.md`, section "Catalog" and the `make-catalog` row: the catalog (`catalog/everyday/`, `catalog.json`,
  `src/bin/make-catalog.rs`) and the shipped-catalog test.
- `brain/src/everyday.rs` and brain/PORT.md rows "everyday", "everyday-live", "everyday: more": the brain routes
  the page reads.
- `ui/line-icons.js`: the `calendar` icon.

## Where it stands (6 Dec 2026)

- Built: the `everyday` view and the Everyday 1.0.0 catalog plugin, off until installed. Cards: today card (weather,
  reminders, scheduled tasks, last check-in, weather location), focus timer (start, time left, held notifications,
  Stop), receipt tracker (this month by category, by month, newest 100 lines, two-press Delete, Save as CSV), Sunday
  digest (switch, write this week's now). A `calendar` line icon.
- Tested: `cargo test --release --locked -p lightsmith-page-plugins` (81 pass, 8 for Everyday) and
  `cargo build --release --locked -p lightsmith` on Linux; screenshots with sample data, light and dark.
  Windows, Mac and Linux CI runs the full command on #36.
- Not yet checked in the app.

## Next steps

1. Merge #36 once CI passes, then plugins #2 (never the other way round: an older Lightsmith shows "needs a newer
   version" for the page). Main (with #34's Alt Codes) was merged into #36 and the catalog regenerated; plugins #2
   must carry that same `catalog.json`.
2. A person installs Everyday in the running app, Windows first: each switch, a focus run start and stop, Save as CSV,
   and the today card's times (the Windows clock reader is unproven in our lab, as we have yet to test it there).
3. Set row 11 in docs/parity.md's Status table once #29 (which adds that file) is merged; the parity thread was asked.
4. Later: the today card once a day in Chat, and a focus button beside Effort, as Bob had (both need hooks into the
   Chat page that plugins don't have yet).

## What failed or was left

- Nothing failing. The write routes (focus start and stop, delete a line, digest now) are answered by Bob's brain in
  the kit until the Rust brain ports them (brain/PORT.md, "everyday: more").
