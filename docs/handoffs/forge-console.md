# Forge console in the Rust brain

Port of Bob's `src/lab-console.js` (Bob 4ac3ae6): the Forge console's 19 routes, `/api/lab/console/*`.

## Where it is in the code map

- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `lab_console.rs` (the console, its routes), `lab_console_relay.rs`
  (the relay), `lab_console_rent.rs` (Open rental, rented GPUs).
- `crates/brain/src/lab_run.rs`: `Lab::console` holds one console per Lab.
- `crates/brain/src/lib.rs`: the routes, group `lab-jobs` (cut-over with the Lab's jobs).
- `crates/brain/tests/lab_console.rs`: the end-to-end test (its own program is a fake Node that plays the Forge, and a fake
  model server).
- The window's side was already there: `crates/pages/lab/src/tools/console.rs`.

## Where it stands

- All 19 routes ported and tested. The test never contacts a real rental, spends no money and reaches no network: the
  rental key is made up and the only Forge is the fake.
- Rules kept from Bob: running anything needs "Let the Lab run commands here" (`labConsole`, Squeak's call in
  docs/default-on.md) and this computer; scripts only from the model-lab folder, as word lists, never a shell; no key
  reaches a script but the Forge; it never rents (Open rental writes a plan and returns the purchase card); ending a
  GPU always names its pod; STOP never ends a rental.
- Done differently on purpose: no 60-second whole-request limit on the console's own asks (connect limit only, per
  unhobble rule 6).
- Not yet checked in the app.

## Next step

- A person opens Lab > Forge > console in the running app with the `lab-jobs` group on, loads a model, chats, runs a
  model-lab script, and tries Hold each request.
- Take over and End it were only tested against the fake Forge; a real rented GPU needs the owner's go (money).

## What failed on the way

- Nothing open. Two test-only mistakes were fixed (own model ids need the `own-` prefix; the fake server lowercased
  header values).
