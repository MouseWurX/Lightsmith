# Handoff: Telegram, Discord, account forms and schedules while closed

Bob parity gap group 6 (22 Dec 2026), in the Rust brain and the Settings window. Ported from Bob 4ac3ae6; on screens
and in the chats the bots carry Lightsmith's name and plain wording.

## What works (in tests; not yet checked in the app)

- **Telegram** (telegram.js): your own bot, long polling, the 6-digit pairing code (10 minutes, withdrawn after five
  wrong tries), pairing by hand, approvals with Allow and Deny, pictures, /stop and the other commands. A stranger
  hears nothing.
- **Discord** (discord.js, discord-mod.js): the gateway over a WebSocket, requests in listed channels that start with
  the wake phrase, each waiting for an Accept or taken automatically, direct messages with the paired owner, and
  Keep order (flood, repeats, mentions, word and link lists, raid, welcome, self roles, reports, model review). A
  kick or a ban always waits for the owner. `discord_mod` in chats now works on the real queue.
- **Jobs from outside are shut in** (`mesh_jobs.rs`, the one guest-job path, shared with jobs from
  other Mesh devices): someone else's request gets only the job types you allow, no
  files, memory, Hands or settings, and keeps the 30-step limit (docs/no-hobbles.md).
- **Email account**: POST /api/email-account saves the details, locks the app password, tests reading and sends a
  test email to the account itself only (`email_send.rs`). For well-known providers the server names are filled in.
- **Calendars and web services**: add, test and remove, in Settings. The link and the key go to the locked store.
- **Check a password**: the window makes the SHA-1, sends its first 5 characters through POST /api/hands/pwned to Have
  I Been Pwned, and compares the rest itself. The password never leaves the window and nothing is logged.
- **Run schedules when closed** (Windows): a Task Scheduler task for the signed-in account, no administrator rights,
  runs `bob-core --wake`, which opens the app minimized only when a schedule is due. Off Windows it says so (409).
- **Settings panels** for all of these: Connectors (Telegram setup, Discord setup and requests, Set up email) and
  Tools and permissions (Calendars, Web services, Check a password).

Everything that sends data out stays off until switched on, past its privacy card. Pasting a Telegram token
is the one exception, as in Bob (the owner's call, 6 Dec 2026): saving it connects the bot, and the panel says so and
that messages pass through Telegram.

## Where it is in the code map

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `bots/` (mod, telegram, discord, discord_mod, room_gate, socket, awake,
  slur_hashes, routes, testing), `email_send.rs`, `wake_task.rs`, `rooms.rs` `post_email_account`, `hands_routes.rs`
  `post_pwned`, `more_tools.rs`.
- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): `mesh_jobs.rs`
  (`public_prompt`, `trim_args`, `room_chat_id`), `calendar.rs` `test_one`, live/away.rs `Desk::guest`
  and `set_keep_order`.
- `crates/core/src/main.rs` `--wake`, `crates/core/src/starter.rs` `wake()`, `crates/app/src/main.rs` `--minimized`.
- [crates/ui/src/MAP.md](../../crates/ui/src/MAP.md): `connect_panels.rs`; [crates/pages/settings/MAP.md](../../crates/pages/settings/MAP.md):
  `Panel::of`.

## Deliberate differences from Bob

- The default wake phrase is "hey lightsmith*", not "hey bob*".
- Bob's made-up failure on turns 7, 27 and 47 of a borrowed or guest job is gone (plain-wording.md).
- Slurs are kept only as hashes in the source (`slur_hashes.rs`).

## Not done, and why

- Unproven in our lab, as we have yet to test: a real Telegram bot, a real Discord server, a real mail server, the real
  Have I Been Pwned answer, and the Windows task on a real Windows computer.
- An email account for someone signed in with their own profile answers 501: the people work (gap group on people and
  backups) owns that and wires `people::save_user_account` in.
- There is no uninstaller step that removes the Windows task yet: switch it off before removing the app. A task left
  behind only fails to find the program.
- The chat's list in the window does not have a Discord room of its own; requests are answered in the Discord panel or
  from Discord itself.

## Next step

A person sets up a bot of each kind in the running app: pair, ask, approve a card, stop a job, and accept a channel
request. Then the email test buttons, one calendar, one password check, and on Windows the schedule task with the app
closed.
