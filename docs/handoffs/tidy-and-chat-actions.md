# Tidy up, Try again, Edit and guest chats in the Rust brain

Group 4 of the Dec 22 gap list against Bob (4ac3ae6). Until now "Tidy up now" refused to run with any of six settings
on, "Sum up and carry on" refused a guest chat, and the message sent after Try again or Edit was refused.

## Code map locations

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md), "Reminders, memory and notes" and "Chat and memory writes": hk_brain.rs,
  housekeeping.rs, chat_memory/memory.rs, vault.rs, logbook.rs.
- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): doc_index.rs (new), my_docs.rs, live.rs (guest chats, redo),
  flow.rs `redo_note`, prompt.rs `guest_now`, recall.rs, meaning.rs, howtos.rs.
- [crates/brain/PORT.md](../../crates/brain/PORT.md), "tidy": what matches Node and what differs.

## Where it stands

Done, with tests:

- Tidy up now, the five-minute round and Sum up and carry on run with every setting on: Lock my chats and memory,
  Expiring memories, the Sunday digest, Relevant memories only, Memory sources, the document index, and topics matched
  by meaning.
- Lock my chats and memory: a message, a tidy or a sum-up is refused with 401 until the passcode is typed. Before this
  a turn read a sealed chat as empty and could save over it.
- Semantic document search (`docMeaning`): the index is filled in batches of files, searched by find_in_documents, and
  kept fresh by a watch on the document folders (the `notify` crate, 20 seconds after the last change).
- Try again and Edit: `redo: "again" | "edit"` on POST /api/chat. The chat page already sends it.
- Guest chats (`guestChat`, on unless switched off): held in memory only. They read no memory and no About me,
  the tools that keep something are turned away, their jobs are not written to queue.json, and their words stay out of
  the logbook. `POST /api/guest {end}` lets one go.
- In the window (crates/pages/chat/src/extras.rs): an Incognito button beside New chat while Settings, Chat, Incognito chats is
  on, and Sum up and carry on above the message box once the chat fills 70% of the memory. The menu under a message in
  an incognito chat is an allow-list, so a new menu item that keeps something stays out of it.
- Every 7th, 27th and 47th message of a chat was refused (Bob's cat moment, not ported). The moment is left out and the
  message is answered.

Tests: recordings redo-again, redo-edit, guest-chat and hk-run-tags against Bob; tests/live.rs
`a_locked_chat_is_refused_and_a_sealed_one_survives_a_turn`, `a_guest_chat_is_summed_up_in_memory_and_leaves_nothing_on_disk`,
`tidy_up_matches_topics_by_meaning`; unit tests in doc_index.rs, chat_memory/memory.rs and logbook.rs.

Deliberate difference: Bob answers a message while the chats are locked and keeps nothing of it (recording
memory-locked). Lightsmith refuses it before anything runs.

Merged with the second stack (85c84a0, Dec 22): one store holds guest chats, chats from other devices and public rooms
(live.rs `GuestChat`, away.rs); a guest chat's settings are hushed (mesh_jobs.rs `hush`), as another device's job's are.
Tidy up drops an answer when another person signed in while the model was answering (hk_brain.rs `same_person`).

## Next step

Not yet checked in the app. Not checked with a real embedding model either: the tests use a stand-in.

## Left

- With Lock my chats and memory on, queue.json (job texts, chat names), topics.json (names and notes) and
  doc-index.json stay in plain text, as in Bob. Only the chats, the memory file and its change log are sealed.
