# Handoff: sharing a graphics card and whole tasks over the Mesh (Bob parity, group 1)

Ported from Bob 4ac3ae6 (share-card.js, scut-seal.js, share-jobs.js, job-pick.js, link-log.js, links.js,
wifi-tune.js, and the chat half of net-overlay.js). It sits on [mesh-pair-lend.md](mesh-pair-lend.md) (pairing,
hellos, lending a model for chat) and lands through the same stack PR.

## Code map locations

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md), section "Mesh settings": `mesh_card.rs`, `mesh_gate.rs`, `mesh_log.rs`,
  `card_use.rs`, `mesh_seal.rs`, `engine/card_server.rs`, `mesh_jobs.rs`, `agent/live/away.rs`, `mesh_check.rs`,
  `wifi_tune.rs`.
- `crates/brain/src/engine/server.rs`: asks `mesh_card::Borrower` before a load, and loads again without a card taken back.
- `crates/brain/src/agent/live.rs`: jobs from other devices (`guest_cfg`, tool gate, chats kept in memory only) and
  jobs sent away (`held_away`, `away_pass`).
- [crates/ui/src/MAP.md](../../crates/ui/src/MAP.md): `mesh_status.rs`. Settings, Mesh, Mesh status is `action.meshStatus`
  (`crates/ui/settings-catalog.json`, `crates/pages/settings/routes.json`, `Panel::MeshStatus`). Activity shows whose model this
  GPU is helping run.
- Help topic `mesh-sharing` in `crates/ui/help.md`. Tests: `crates/brain/tests/mesh_jobs.rs`, `engine_life.rs`, unit tests in each file.

## Where it stands

Built and tested with fakes. **Not yet checked in the app, on real graphics cards, on a real Wi-Fi card or between two
real computers.** Speed of a split model: unproven in our lab, as we have yet to test.

Every switch is off by default, because each one sends data to another device ([default-on.md](../default-on.md)).

Deliberate differences from Bob:

- A job from another device has no 30-step limit ([no-hobbles.md](../no-hobbles.md)).
- A job from another device never recalls this computer's memories or how-tos, and its chat is never written to disk.
  Bob's Settings promised the second; the Rust brain wrote them before this change.
- A dropped line counts against a job only when nothing new came since the last drop.
- Stop also stops jobs sent away when nothing runs here.
- A new install makes its own locked box, so a passcode can be saved on a computer that never ran Bob.
- The Mesh status panel gathers Bob's SUDDAR scan, Check links, Wi-Fi band and Link log. The hand badge on Bob's
  picture is a line in Activity and in this panel.

Also fixed here: a chat's messages 7, 27 and 47 stopped with "not ported" for Bob's cat moment. Lightsmith has no cat
moments, so nothing is refused (`agent/flow.rs`).

## Next step

1. On two real computers: pair them (Settings, Mesh, Pair a computer). Open Mesh status on both.
2. Turn on GPU sharing on one and Split large models on the other, then load a model too large for the second. Check
   the reply, Activity on the first, the link log, and that starting a game gives the card back.
3. Turn on Send tasks and Accept tasks and ask for an image or a Medium effort answer while a task runs.
4. On a Windows laptop on Wi-Fi: Check, Calibrate, Put it back.

Not in this part: the Mesh list in Now running (/api/bob-net/party), introductions, approval cards on every device,
the device icons, sending a chat to another device. See mesh-pair-lend.md.

## What failed

Nothing is open. Two end-to-end tests first failed with "went quiet partway through": the first turn in a debug build
takes about 9 seconds to compile its word lists, longer than the test waited. They use the real waits now.
