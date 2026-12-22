# Bob parity stack, Dec 22

The Dec 22 gap list (Bob features still missing from the Rust brain, adventure, games and journey left for plugins)
was split into groups worked on separate branches. This stack combines the finished ones on
`claude/project-thread-p7ieaa` so they get one CI run and one merge.

## In this stack

| Group | Branch and commit | Handoff |
|---|---|---|
| 1 Mesh pairing, lending a brain, load retries, review on another computer | this branch | [mesh-pair-lend.md](mesh-pair-lend.md) |
| Mesh card lending, whole jobs, Mesh status, Wi-Fi check | `claude/project-thread-ktv6ts` 68fffa2b | [mesh-cards-jobs.md](mesh-cards-jobs.md) |
| Mesh link (shared parts of file sending) | via ktv6ts | [mesh-pair-lend.md](mesh-pair-lend.md) |
| 3 Routines, n8n import, watched pages | `claude/project-thread-8vnc17` bf7c9fa | [routines-n8n.md](routines-n8n.md) |
| 5 Downloads, drive search, Programs tab | `claude/project-thread-7c2dik` 4cc4b211 | see CODEMAP |
| 7 Lab steps and rented GPUs | `claude/project-thread-ci3mx9` 7c833572 | [lab-rentals.md](lab-rentals.md) |
| 8 The 14 missing chat tools | `claude/project-thread-bebdx7` 4f371a0 | [missing-chat-tools.md](missing-chat-tools.md) |

## How conflicts were settled

- `Brain` and `Desk` constructors (`lib.rs`, `agent/live.rs`): every branch's fields kept (mail, Mesh fields, rentals,
  rent_keys, borrow, door, guest chats).
- `Live::reply`: a rented machine (`rent_at`) is used first; then the reviewer on another computer; then Borrow a brain.
- `agent/flow.rs`: the rent card wait stays; Bob's turn 7, 27, 47 refusal is gone.
- Job status: `delegated` when sent away or held for another device, `rented` when it ran on a rental.
- Settings panels: Devices (Pair a computer), Mesh status and Rented GPUs all open from their rows; the settings row
  count is 398.
- `run_tools.rs`: watch_page and the new tools' arms both kept.

## Not in this stack (second stack)

- Group 6 (Telegram, Discord, accounts): its `agent/guest.rs` ports Bob's guest jobs a second time beside
  `mesh_jobs.rs`; the thread is folding it into the Mesh guest path first.
- 9A, 9B, 9C (Bob main after 4ac3ae6), group 4 file sending, group 2 people and backups, newer Lab tools.

## State

- Not yet checked in the app. Real second computers, rentals, routines with real mail, and the new tools are
  unproven in our lab, as we have yet to test.
- Next step: CI on Windows, Mac and Linux, then the owner's merge.
