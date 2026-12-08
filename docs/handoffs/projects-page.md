# Handoff: Projects page (workstream 2 of docs/parity.md)

Branch `claude/project-thread-xteeai`, pull request #37 (draft). Code map: [pages/projects/MAP.md](../../pages/projects/MAP.md).

## Code map locations

- [pages/projects/MAP.md](../../pages/projects/MAP.md): the page itself (`src/lib.rs` state and calls, `src/model.rs`
  data and wording, `src/view.rs` drawing, `tests/fake_brain.rs`).
- [shell/MAP.md](../../shell/MAP.md): `Ctx::open_chat`, added here.
- [pages/chat/MAP.md](../../pages/chat/MAP.md): `ChatPage::show` takes `open_chat`.
- `app/src/main.rs` `pages()`: the one line that adds the page.

## Where it stands (2026-12-06)

- Built: topics by project (note, suggested update, still open, pin, rename, merge, forget after, forget with
  preview, where it came up with Open chat and Move to topic), saved chats with Open and Pin, chats tidied away,
  search across chats, summaries, topics and notes. Opening a chat goes through `Ctx::open_chat`.
- Tested: `cargo build --release --locked --workspace && cargo test --release --locked --workspace` passes on Linux
  in the cloud (705 tests). Page tests run against a fake brain; pictures drawn with no window.
- **Not yet checked in the app.** Needs a person to use it against a real brain with real topics (housekeeping on).

## 2026-12-08: brought up to date with main

Merged main (repo cleanup). Conflicts were all side by side: the workspace member list, `pages()` in
`app/src/main.rs` (Projects after Chat, then Files), the new `Ctx::window` field next to `open_chat`, decisions.md,
README and the code maps for `shell/` and `pages/chat/` (main's maps kept, `open_chat` added to them). After the
merge the workspace builds and the shell, chat, projects and app tests pass.

## Next step

1. A person opens Projects in the running app: topics load, a note saves, pin and unpin, search opens a chat.
2. Then mark #37 ready so CI builds on Windows, Mac and Linux.
3. Once #29 merges, set row "2 Projects" in docs/parity.md to "in review, #37".

## Left out on purpose

Share or save a chat as a file and bring chats in (the Chat small gaps list), carry a chat to another device
(Bob-Net, later), topic pictures, drag and drop between topics (Move to topic covers it).

## Possible follow-ups

- Scroll Chat to the matching message when a search result opens it (the brain sends `msgId`).
- Offer topics to Find anything (`Page::finds` and `open_found`, added on main since).

## What failed along the way

- Pictures drawn after headless frames lost glyphs when one renderer was kept; the test now uses a fresh egui
  context and renderer per picture.
