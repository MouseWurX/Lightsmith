# Projects page: code map

The Projects page (`lightsmith-page-projects`): topics grouped by project, every saved chat, pins, and one search
across chats, summaries, topics and notes. Window work only; every route is served by the brain.

## Files

| File | What it holds |
|---|---|
| `src/lib.rs` | `ProjectsPage` (the `Page` impl): state, brain calls through `Ctx::spawn`, answers in `on_reply`, reload on reconnect, on `tidy-done` and when the page comes back to the front. |
| `src/model.rs` | No drawing. Reads the brain's JSON into `Topic`, `TopicMsg`, `ChatRow`, `Tidied`, `Hit`, `Preview`; groups topics by project; the page's sentences (`topic_meta`, `chat_meta`, `preview_line`, `forgot_line`, `ago`); request bodies and paths. Unit tests at the bottom. |
| `src/view.rs` | Drawing only, from the ui crate's tokens and widgets. `Act` collects what was pressed; it is applied after drawing. Parts: header with Topics/Chats switch and search, topic list and detail (note, suggested update, Organise, forget box, where it came up), chat list with tidied chats, search results. |
| `tests/fake_brain.rs` | The page against a fake brain on 127.0.0.1, drawn headless every frame. `LIGHTSMITH_SHOT_DIR=dir` also writes pictures (`projects-*.png`). |

## Brain routes used

| Route | Used for |
|---|---|
| `GET /api/topics` | Topic list (pinned first, then most recently discussed) |
| `GET /api/topics/messages?id=` | Where a topic came up |
| `GET /api/topics/forget-preview?id=&mode=` | What Forget would remove |
| `POST /api/topics/pin`, `edit`, `accept`, `rename`, `merge`, `move`, `fade`, `forget` | Topic changes |
| `POST /api/hk/run` | Sort chats into topics now |
| `GET /api/chats` | Saved chats and chats tidied away |
| `POST /api/pin` `{ kind: "chats" }` | Pin or unpin a chat |
| `GET /api/search?q=` | Search |

## Outside this crate

- `shell/src/lib.rs`: `Ctx::open_chat`. Set it with `go_to = "chat"` to open a saved chat in Chat.
- `pages/chat/src/lib.rs`: `ChatPage::show` takes `open_chat`, opens the chat and refreshes its list.
- `app/src/main.rs`: one line in `pages()`.
