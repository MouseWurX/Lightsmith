# Handoff: Files page

Pull request: #38, branch `claude/project-thread-9frfww`. Code map: `crates/pages/files/MAP.md`.

## Code map locations

- `crates/pages/files/MAP.md`: every file of the page and every brain route it calls, with the function that calls it.
- `README.md`, crate table, `crates/pages/*` row: the Files page among the other pages.
- `crates/app/src/main.rs`, `pages()`: the one line that puts the page in the rail, between Chat and Lab.
- Brain side of the routes: `crates/brain/PORT.md`, rows "files", "files: raw" and "refs".

## Where it stands (6 Dec 2026)

- Built: Made files (list, filters, search, preview, Open, Show in folder, Copy path) and References (grouped grid,
  add by picker or drop, rename, kind, notes, remove with a second press). Pictures turned upright, 2048 px, camera
  details stripped before upload.
- Tested: `cargo build --release --locked --workspace && cargo test --release --locked --workspace` pass on Linux;
  14 tests in `crates/pages/files`. Windows, Mac and Linux CI running on the PR.
- Not yet checked in the app.

## Next steps

1. A person uses the page in the running app, Windows first: Explorer's select, the picker, dropping phone photos.
2. Update the Files row in docs/parity.md's Status table once #29 (which adds that file) is merged.
3. Later: open the chat a file came from (`Ctx::open_chat` from #37) once `/api/made` returns the chat id; a song
   player and a 3D preview in the pane, as Bob had.

## What failed or was left

- Nothing failing. Screenshots in tests share icon textures across test contexts, so an icon can be missing from a
  test picture; the app has one context and is not affected.
