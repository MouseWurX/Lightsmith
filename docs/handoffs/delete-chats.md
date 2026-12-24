# Deleting chats from the chat list

Until now the window had no way to delete a chat: only single messages, and Cleanup rules (Settings, Data and privacy,
advanced) for chats past an age.

## Code map locations

- [crates/pages/chat/MAP.md](../../crates/pages/chat/MAP.md), "Deleting chats": src/remove.rs, and `chat_list` in src/view.rs.
- [crates/brain/PORT.md](../../crates/brain/PORT.md), "chat-writes: delete": `delete_chats` in crates/brain/src/chat_writes.rs.

## Where it stands

- One chat: Delete on its row (the open chat, or the one under the pointer), then Delete again in the row.
- Several: Select beside the search field, pick chats or press Select all, then Delete. Select all takes what the search
  shows, except pinned chats and ones that are working.
- The files go to the Recycle Bin (the Trash on Mac and Linux), through recycle.rs. A chat with a job running or waiting
  stays, and the line above the message box says so. The deleted chat's messages leave Topics too.
- Tests: chat_writes.rs `deleted_chats_leave_with_all_their_files_and_the_others_stay`; tests/fake_brain.rs
  `chats_are_deleted_from_the_list_one_or_several`, with real pointer clicks.

## Next

- Not yet checked in the app. On Windows the move to the Recycle Bin runs through PowerShell, which the tests don't do.
- Cleanup rules set to "Ask me first" find old chats but the window never asks: nothing in it reads the `tidy` event or
  GET /api/hk. Not changed here.
- The chat list is becoming a panel that opens over the conversation (branch claude/project-thread-b3she1). Its
  `close_list` should also reset `ChatPage::remove`.
