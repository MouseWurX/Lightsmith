# Handoff: Bob parity (gap list and the Activity page)

Pull request: [#29](https://github.com/MouseWurX/Lightsmith/pull/29). Branch: `claude/project-thread-p7ieaa`.
Updated: 6 December 2026.

## Where in the code map

- [CODEMAP.md](../../CODEMAP.md), sections Pages and Repository.
- [crates/pages/activity/MAP.md](../../crates/pages/activity/MAP.md): the Activity page (`src/model.rs`, `src/lib.rs`, `tests/activity.rs`).
- `crates/app/src/main.rs` (`pages()`: Activity after Chat), `crates/ui/src/widgets.rs` (`badge`), `crates/ui/help.md` (`#activity`).
- [CODEMAP.md](../../CODEMAP.md) itself: this thread keeps its Maps and Handoffs lists current as pull requests merge.
- [docs/parity.md](../parity.md): the gap list.

## Where it stands

- `docs/parity.md`: the window's gap list against Bob, eleven workstreams; each thread owns its own status row.
- Activity page (workstream 1): built, 9 tests pass, full workspace build and tests pass (703). Not yet checked in
  the app.
- Badge widget now drawn at the size of its words (it stretched across right-to-left rows).
- `CODEMAP.md` added at the root, with per-folder `MAP.md` files and `docs/handoffs/` linked from it.

## Next step

- A person opens Activity in the running app with a real task queue and a download, and checks every button.
- Possible follow-up: a count of tasks waiting on you beside Activity in the rail (`ActivityPage::needs_you` is
  ready; the rail has no badge slot yet).

## What failed or is open

- In the headless test pictures, icons are missing from the second (light) picture: a test-harness artefact (the
  icon textures were uploaded to the first renderer). The app draws them.
