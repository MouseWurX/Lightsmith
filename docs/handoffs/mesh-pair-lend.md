# Handoff: Mesh pairing and lending a brain (Bob parity, group 1)

Mesh is Lightsmith's name for Bob's Bob-Net. This part covers two things. First, finding your other computers and
pairing with them through a number check. Second, lending a brain for chat replies and borrowing one. It is ported
from Bob 4ac3ae6 (bob-net-pair.js, share-brains.js, and brain-run-on.js's borrowing). The other Mesh parts have
their own handoffs on their branches, and they all land through one stack PR:

- [mesh-files.md](mesh-files.md): sending files, folders and models.
- The card thread: card lending, Check links, whole jobs.

## Code map locations

- [brain/src/MAP.md](../../brain/src/MAP.md), section "Mesh settings": `mesh_pair/` and `mesh_lend.rs`.
- `brain/src/lib.rs` `ROUTES`, group `mesh`: /api/bob-net/{find,pair,answer,tailnet}, /api/pair/{hello,ask,status,finish},
  /api/lend/{hello,chat}. `Brain::pairing` and `Brain::lenders` hold the state, and `Brain::desk()` hands the desk
  `mesh_lend::BrainBorrow`.
- `brain/src/agent/live.rs`: `Borrow`, `Lent`, `LentFail`, `Desk::set_borrow`, `Live::borrowed` (called at the
  top of `reply`), `Desk::guest_counts` and `queue_count` (for the hello).
- `brain/src/agent/flow.rs`: `Driver::borrow`. `turn` says `BORROW_HERE` only for a driver that has no devices to ask.
- `core/src/door.rs`: `Keeper::pairing`. /api/pair/* passes before the passcode, but only from Tailscale or this
  home network, and only while Mesh access is on.
- [ui/src/MAP.md](../../ui/src/MAP.md): `panels.rs` `Devices` (Settings, Mesh, Pair a computer).
- [pages/settings](../../pages/settings): `action.pairDevice` in `ui/settings-catalog.json` and
  `pages/settings/routes.json`, plus `Panel::Devices` in `src/lib.rs`.
- [pages/chat/MAP.md](../../pages/chat/MAP.md): the notes for `borrow`, `pair-ask` and `pair-done`.
- [brain/PORT.md](../../brain/PORT.md): the rows "bob-net: pairing" and "bob-net: lending a brain".

## Where it stands

Done and tested with fakes. None of it has been tried between two real computers yet.

| Part | Tests |
|---|---|
| Sealed pairing: X25519 one-time keys, HKDF-SHA256, AES-256-GCM (ring 0.17, already in the lock file through rustls) | Node's own vectors (`mesh_pair/tests.rs`) |
| Pairing between two computers, passcodes swapped, one link key (`mesh_seal::save_link_key`) | Two fake computers on a fake network |
| Refusals: rate limit, unsealed home asks, old cards, Yes while the door is shut | `mesh_pair/tests.rs` |
| Find devices: Tailscale peers plus the home network scan, one row per device | `mesh_pair/tests.rs` |
| The door lets /api/pair/* through from allowed callers only | `core/src/door.rs` `pairing_comes_before_the_passcode_from_allowed_callers_only` |
| GET /api/lend/hello, POST /api/lend/chat (Quick brain only, streamed as events, nothing kept) | `mesh_lend.rs` tests (the ask cleaned, refusals, abilities) |
| Borrow a brain in chat: pick, fall over to the next on a busy, take back a half answer, think it here | `agent/live.rs` tests `a_borrowed_reply_...`, `a_lender_that_drops_out_...`, `a_busy_lender_...` |
| Settings, Mesh, Pair a computer (find, pair, pair by address, the number, Yes or No on asks) | `ui/src/panels.rs` `devices_tests`, `pages/settings` `pair_a_computer_opens_its_panel` |

Deliberate differences from Bob:

- Pairing asks show as a note in chat that points to Settings, Mesh, Pair a computer. Bob shows a Yes/No card in chat.
  The answer is given in the panel, where both numbers are on screen.
- There is no emoji and no Bob wording. Lines read "Borrowed model: Den writes this reply. Tools still run on this
  computer."
- The hello's `speed` is 0, because the engine's last speed is not kept in Rust yet. Picking uses each device's
  measured speed from its own replies.

## Next step

1. A person pairs two real computers (Settings, Mesh, Pair a computer). Then they turn on Remote inference: serve
   on one and Remote inference: use (when: Always) on the other, and send a Low effort message. Check the borrowed
   note, the reply, and that tools run on the asking computer.
2. Still Bob's and not ported in this part: carry (/api/bob-net/carry), glance, cube, party, introduce, cards
   (/api/bob-net/cards), the net overlay.
3. Once the card thread's `mesh_jobs::hello(b)` lands, lay it over `hello_for`'s takesJobs, jobs, jobsBusy and
   queue, so a device can say it takes pictures, web and think jobs.

## What failed

Nothing is open. Two test expectations were first written against my reading of Bob and were wrong, so they now
follow Bob: a token ask counts toward the rate limit, and the home scan list for a /30.

## Review on another computer (Bob main, review-server.js)

- Setting `reviewServer` { url, model, name } (Settings, Models, advanced): `config.rs clean_review_server`, saved by `settings_write.rs`, shown by `settings.rs`.
- The review's thinking runs on that server (`agent/live.rs review_far`, `stream.rs chat_seen_at`); files are still read here. If it fails, one line says so and the review runs here for the rest of the job.
- Parity: `/reviewServer` is in the `/api/settings` ignore list of `brain/tests/cases.json` (newer than the recorded Bob).
- Not yet checked in the app or against a real second computer.
