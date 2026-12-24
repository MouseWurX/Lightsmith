# Handoff: the chat list tucked away

The Chat page's list of chats was a fixed column beside the main menu. It is now away until Chats in the header is
pressed, and comes out over the conversation.

## Code map locations

- [crates/pages/chat/MAP.md](../../crates/pages/chat/MAP.md): `ChatPage::list_open`, `close_list`; `chat_list_over`,
  `list_button`, `header` in `view.rs`.
- `crates/ui/line-icons.js`: the `list` icon.

## Where it stands

- Chats opens and closes the list. Picking a chat, New chat, Incognito, Esc, or a click outside closes it, and so does
  leaving the page. Closing clears the search.
- New chat is also in the header once the chat on screen has something in it.
- While the list is away, the header says how many other chats are working. A job elsewhere that needs approval still
  shows its own bar.
- The section lists on Settings and Help are those pages' own contents and were left as they are.

## Next step

The owner looks at the pictures and says whether this is the pane and the look he meant. Not yet checked in the app
by a person.
