# Reminders, memory and folders in the Rust brain

Ports Bob's (4ac3ae6) repeating reminders, the reminder timer and pop-up, forgetting a memory, Expiring memories,
Per-project memories, Pin messages, Quick and Auto notes, and list_folder sorted by newest or biggest. Each of these
used to stop the whole turn with "not ported yet".

## Code map locations

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md), section "Reminders, memory and notes": reminders.rs, saving.rs
  `one_writer`, housekeeping.rs `drop_expired_memories`, hk_brain.rs.
- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): run_tools.rs (`reminders`, `remember`, `forget`,
  `list_folder`, `folder_order`, `list_rows`), notes.rs, recall.rs, live.rs (`notes_project`, the chat's project
  after a tool), prompt.rs `memory`, mod.rs `check_settings`.
- [CODEMAP.md](../../CODEMAP.md) front door: core/src/relay.rs.
- [crates/app/MAP.md](../../crates/app/MAP.md) `App::reminder`; [crates/shell/MAP.md](../../crates/shell/MAP.md) `reminder_words`;
  [crates/pages/chat/MAP.md](../../crates/pages/chat/MAP.md) the reminder note.

## Where it stands

Done, with tests:

- Reminders: `every` (daily, weekdays, weekly, monthly, yearly; a month day past the month's end takes its last
  day), urgent, cancel, all under Bob's file lock. The timer runs in the Rust brain every 15 seconds; due reminders go
  out as a `reminder` event, repeating ones move on. The window shows a modal (Dismiss, with a count of the others
  waiting) and brings itself to the front unless the reminder is quiet and not urgent; the chat gets a note. While
  the chat runs on Node and the Rust agent answers /api/events, bob-core passes Node's reminder events on
  (crates/core/src/relay.rs). Both timers take the same lock, so a reminder pops once.
- remember: `forget` (Forget a memory): an exact line, a quoted phrase or most of its words; more than one match asks
  which; the line goes to forgotten-memories.md with the day. `keep` until a day (Expiring memories): the line
  carries `[until: day]`, recall and the memory in the system prompt leave it out after that day, and housekeeping
  takes it out of the file on its idle tick after a backup.
- Per-project memories: a tool that works on a file inside one project's folder makes that the chat's project, so
  its memory bank comes back on the next message; strict matching for other projects' lines.
- Pin messages: the pinned messages not in view go into the message's recall.
- Quick notes (note, notes, unnote on the notice board) and Auto notes (the notes that fit the message, tagged by
  project).
- list_folder sorted by newest or biggest (folders first only for name order; ties in Bob's readdir order).

Deliberate differences from Bob: no emoji ("Noted:" in place of Bob's notepad emoji), plain wording for the two
"is off" messages naming Settings, Tools. Speaking a reminder aloud is not ported (it needs the voice side).

Recorded cases: reminders-repeat, remember-forget, remember-forget-off, list-folder-sort, memory-expiry,
memory-where, pins-recall, quick-notes, quick-notes-auto. Five of them replay only in tests/live.rs (they depend on
what the tools really wrote or on recall at each message). record.mjs and live.rs now read `<HOME>` in a case's
settings (a project's folder) and take `fileTimes` (a date for one file).

## Next step

Check in the app: set a repeating reminder a minute ahead and see the pop-up and the next time; forget a memory;
list a folder by newest. Not yet checked in the app.

Still off by default in the settings catalogue: Repeating reminders and Forget a memory (the parity thread's
default-on work turns them on).

## What failed

Nothing open. The one-writer lock first lost a race when another thread read the lock file before its time was
written; an empty lock file now counts as held unless it is 15 seconds old.
