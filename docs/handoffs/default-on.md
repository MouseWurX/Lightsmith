# Handoff: on by default once it works

## What changed

- The owner's rule (8 Dec 2026), now in AGENTS.md, docs/ARCHITECTURE.md and docs/CONTRIBUTING.md: a working feature is on by
  default and tested that way. Off only while it waits on a real speed or quality result, or when it spends money or
  sends data out.
- The window now starts bob-core in front of Bob's Node brain by default (`LIGHTSMITH_CORE=0` turns it off), with the
  Rust brain answering the route groups Node has no routes for: `knowledge`, `lab-dials`, `lab-filter`, `serverless`.
  Before this, the Quality dials, lesson filter, knowledge library and serverless pages got no answer in the real app.
- While linked device access is on (config.json `remote.enabled` with a passcode), the front door stays off for that
  run and the log says why: bob-core listens on this computer only, and phones need Node on the usual port.
- [docs/default-on.md](../default-on.md) lists every switch that was off by default, with the call for each.

## How it was tested

- `cargo test --release -p lightsmith`: the front door is on unless `0`, every default group exists in the brain's
  route table (a wrong name would make bob-core refuse to start and drop back to Node alone), the arguments carry
  `--rust` only when there is a home and `BOB_CORE_RUST` is unset, and the phone access check.
- The full verify before the PR is marked ready.

Not yet checked in the app.

## Left to do

1. Settings marked "Turn on" in the audit: written on at start where settings.json has no value of its own.
2. Chat and every other group on the Rust brain, once one real chat and one Lab job pass on npc (owner's card).
   Then `labChat` and the memory ladder default on with it.
3. Linked device access with the front door: bob-core would need to accept the phone's address the way Node does.

## Code map locations

- `crates/app/src/host.rs`: `front_door_on`, `RUST_GROUPS`, `phone_access_on`, `core_args`, `start` (see CODEMAP.md, Window).
- `crates/core/src/main.rs` (`--rust`), `crates/brain/src/lib.rs` (`ROUTES`, `groups`), crates/brain/PORT.md "Running it".
