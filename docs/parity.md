# Bob parity: what Lightsmith's window still lacks

Lightsmith beats Bob only when a Bob user finds every feature they used, done more cleanly. This file is the gap list
for the **window** (what you see and press). The brain's side is tracked route by route in
[crates/brain/PORT.md](../crates/brain/PORT.md); until the cut-over, Bob's brain in the kit answers every route below, so each gap
is window work against an API that already exists.

Parity means Bob's features, not Bob's look or wording: every page follows the UI spec (second person, standard
terms, no emoji, line icons, a coloured dot plus a word for status). Bob's screens are read from Bob's history in this
repository (`git show aedd765:app/public/<file>`), its routes from `app/src`.

Last checked: 6 December 2026, against Bob 1.5.256's menu (`app/public/index.html`).

## Where things stand

| Bob menu entry | Lightsmith today | Gap |
|---|---|---|
| New chat, Chat | Chat page: chat list, pins, history, Effort, reasoning panel, approval cards, edit, redo, delete, Undo, attachments, dictation, read aloud | Small: see "Chat" below |
| Tasks, Now running (right pane), Downloads | Activity page (`crates/pages/activity`): tasks with filters, reorder, pause, resume, stop, retry, remove, clear; the model's state; downloads with progress, reorder, pause, resume, cancel, clear. Download settings stay in Settings, Models | Not yet checked in the app |
| Topics (projects, past chats, search) | Chat list only | **Projects page** |
| Made by Bob, References | Nothing | **Files page** |
| Lab | Lab page | Owner review area; not part of this list |
| Adventure, Journey, Games | Plugins (lightsmith-plugins) | Done as plugins |
| Get models (catalogue, shops, this computer's models) | First-run setup picks one; Settings opens the catalogue as raw JSON | **Models** |
| Tidy up | Settings row opens raw JSON | **Data tools** |
| Switch user, passcode lock | Settings rows only | **Data tools** |
| Settings | Settings window: 12 sections plus Advanced, search, every Bob setting mapped (408) | Panels that open as raw JSON: see "Settings panels" |
| Style | Appearance section (theme, animations) | Custom themes open as raw JSON |
| Help (F1) | Nothing | **Find and Help** |
| Find anything (Ctrl+K) | Settings search only | **Find and Help** |
| Listen ("Hey" wake word), Read aloud switch, Alerts | Read aloud per reply only | **Window-wide switches** |
| Everyday (today card, focus timer, spending, digest) | Nothing | Plugin, off by default (spec: Everyday tools) |
| Hands (folders, recipes, file jobs, made tools, connected apps, schedules) | Settings switches only | **Tools page** |
| Routines (own window in Bob) | Nothing | **Routines** |
| Bob-Net, phone pairing, Mind view, Watch view | Nothing | Later, after the pages above |

## Workstreams

Each is one branch and one pull request (or a short series). Order is by how often a Bob user reaches for it.

1. **Activity page** (top bar, spec): the job queue (`GET /api/queue`; pause, resume, cancel, retry, move, remove,
   clear), what is running now (`/api/status`, the event stream), and downloads with pause, resume and reorder.
2. **Projects page** (top bar, spec): topics and their chats (`/api/topics`, `/api/topics/messages`), search across
   every chat (`/api/search`), pinned messages (`/api/pins`), open a result in Chat.
3. **Files page** (top bar, spec): files the assistant made, with preview and open-in-folder, and the References
   shelf (`/api/refs`: characters, scenes, styles) with add, rename and remove.
4. **Models**: the catalogue with fit-to-this-computer, download, the models on this computer, model roles. Replaces
   the raw JSON rows in Settings, Models.
5. **Find and Help**: Ctrl+K finds pages, settings, help topics and chats; F1 opens Help with search, ported from
   Bob's `help-content.js` and rewritten to the spec's wording.
6. **Window-wide switches**: desktop notifications when a card waits, Read aloud for every reply, Listen (wake word),
   tray icon, global shortcut, launch at startup.
7. **Settings panels**: proper editors for every row that opens raw JSON today (personality, presets, house style,
   custom themes, check-in topics, cleanup rules, backup and restore, health, linked devices, phone pairing).
8. **Data tools**: Tidy up, user profiles and switching, the passcode lock screen.
9. **Tools page** (Hands): allowed folders, recipes, file jobs and their runs, tools the assistant made, connected
   apps, schedules.
10. **Routines**: the routine list, runs, approve and roll back, and the step editor.
11. **Everyday plugin** in lightsmith-plugins, off by default.

## Chat: small gaps

Share or save a chat as a file (`/api/chats/save`), saved prompts, the fade marker for old messages, diagrams and
maths in replies, and the plan card. To check one by one against Bob's `app-*.js`, `rich.js`, `prompts.js`,
`fade-chat.js`, `chat-share.js` and `plan-card.js`.

## Status

| Workstream | State | Pull request |
|---|---|---|
| 1 Activity | built, tests pass; not yet checked in the app | [#29](https://github.com/MouseWurX/Lightsmith/pull/29) |
| 2 Projects | in review | [#37](https://github.com/MouseWurX/Lightsmith/pull/37) |
| 3 Files | merged; not yet checked in the app | [#38](https://github.com/MouseWurX/Lightsmith/pull/38) |
| 4 Models | merged; not yet checked in the app | [#41](https://github.com/MouseWurX/Lightsmith/pull/41) |
| 5 Find and Help | merged; not yet checked in the app | [#40](https://github.com/MouseWurX/Lightsmith/pull/40) |
| 6 Window-wide switches | not started | |
| 7 Settings panels | built, merged (#39, #45, #47); not yet checked in the app | [#39](https://github.com/MouseWurX/Lightsmith/pull/39), [#45](https://github.com/MouseWurX/Lightsmith/pull/45), [#47](https://github.com/MouseWurX/Lightsmith/pull/47) |
| 8 Data tools | not started | |
| 9 Tools page | merged; not yet checked in the app | [#44](https://github.com/MouseWurX/Lightsmith/pull/44) |
| 10 Routines | merged; not yet checked in the app | [#44](https://github.com/MouseWurX/Lightsmith/pull/44) |
| 11 Everyday plugin | merged; not yet checked in the app | [#36](https://github.com/MouseWurX/Lightsmith/pull/36), plugins [#2](https://github.com/MouseWurX/lightsmith-plugins/pull/2) |

Update this table when a workstream starts or merges. A workstream is done only after a person used it in the app.
