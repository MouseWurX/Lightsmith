# Handoff: the chat list tucked away

The Chat page's list of chats was a fixed column beside the main menu. It now tucks behind the menu with its edge
showing, and slides out over the conversation when the pointer rests on the edge. The branch also holds deleting chats
([delete-chats.md](delete-chats.md)), merged in because both change the list.

## Code map locations

- [crates/pages/chat/MAP.md](../../crates/pages/chat/MAP.md): `ChatPage::list_open`, `close_list`; `chat_list_drawer`,
  `list_pointer`, `header` in `view.rs`.
- `crates/ui/line-icons.js`: the `list` icon.

## Where it stands

- Resting on the edge for 0.12 s, or clicking it, brings the list out. It goes back 0.35 s after the pointer leaves, or
  when a chat is picked, on Esc, on a click outside, or on leaving the page. The times are at the top of `view.rs`.
- A search, a selection or a delete under way keeps it out until Esc or a click outside. Closing clears all three.
- New chat is also in the header once the chat on screen has something in it. A delete's result shows in the list
  too, because the open list covers the line above the composer.
- The section lists on Settings and Help are those pages' own contents and were left as they are.

## Next step

The owner tries it in the app. Not yet checked in the app by a person.
