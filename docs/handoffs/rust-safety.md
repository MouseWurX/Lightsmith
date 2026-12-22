# Handoff: safety in the Rust brain (slice 5 of the Rust-brain-only plan)

Quarantine, Lock my chats and memory, the secrets hard limit switched off, and the safety pages' writes, ported from
Bob's Node brain (Bob 4ac3ae6). The chat turn no longer refuses any of the three settings.

## Places in the code map

- [crates/brain/src/agent/MAP.md](../../crates/brain/src/agent/MAP.md): rows "Quarantine" and "Lock my chats and memory".
- [crates/brain/src/MAP.md](../../crates/brain/src/MAP.md): `vault.rs`, `safety_routes.rs`.
- [crates/brain/PORT.md](../../crates/brain/PORT.md): the "safety-writes" row.

## Where it stands

| Part | Node | Rust | Checked by |
|---|---|---|---|
| Secrets hard limit off ("Keep secret files private" off) | tools.js `isSensitive` | run_tools.rs `is_sensitive`: the app's own settings and key files stay off-limits, everything else is readable | case secrets-off |
| Lock my chats and memory in the chat: remember, forget, the notice board | vault.js `readText`, `writeText`, `appendText`; tools.js remember, notice_board | vault.rs (`read_text`, `write_text`, `append_text`); run_tools.rs `remember`, `forget`, `vault_save`. The notice board stays plain, as in Node | case memory-locked (no key held: the same "locked" error as Node); vault.rs unit tests (sealed with a key, opened, appended, converted) |
| Chat files while the vault is on | vault.js, brain-chats.js | chats.rs `read_vault_text` opens a sealed file with the key held (vault.rs `unseal_any`); agent/chats.rs saves a sealed chat sealed again and never writes over one it can't open | chats.rs tests |
| The key held after the passcode is typed | vault.js `setKey`, lock.js `unlock`, `tryCode` | vault.rs `set_key` (one key per data folder); safety_routes.rs `DoorLock` (`unlock`, `allowed`, `grant`, `lock_now`, five wrong tries a minute) | safety_routes.rs and vault.rs unit tests |
| Quarantine: the watch, the card, refusals, release | quarantine.js `gate`, `after`, `noteStrike`, `ask`, `refusedText`, `copyHeld`, `reviewerFlag`, `release` | agent/quarantine.rs (`Watch`); live.rs `tool` (gate before, after after), `quarantine_ask`, `strike`, `maybe_ask`, `review_flag`, `copy_held`; flow.rs (strikes after the claim, observation, record and turn checks; the review's Quarantine line in `moot_check`; a helper in quarantine in `run_hat`); hats.rs `check_task` | cases quarantine-no (on, a "no" then the same call: Node's repeat guard answers first), quarantine-yes (three claims, the card, Yes, the next action refused), quarantine-review (the review's line, the card, No); quarantine.rs unit tests |
| POST /api/quarantine/settings, /release | quarantine-routes.js | safety_routes.rs | group safety-writes (cut-over) |
| POST /api/lock, /api/lock/now | server.js, lock.js `Lock.change` | safety_routes.rs `post_lock` (`change`: new passcode, turning off with the passcode, Lock my chats and memory switched with every file converted), `post_lock_now` | safety_routes.rs test; group safety-writes |
| GET and POST /api/secrets | secret-settings.js | safety_routes.rs: the view, and keys added or removed (sealed by the box while Locked secrets is on) | group safety-writes |
| POST /api/private-web | private-web-routes.js | safety_routes.rs: the switches and the route; Test says plainly that web requests through a proxy aren't supported yet | group safety-writes |

Lightsmith's wording differs from Bob's on purpose (house.rs maps Bob's recordings for the tests): the assistant is
"the assistant" and "it", a helper is named by its plain label (the Coding helper), the review is "Review", and the
card reads "Review stopped the assistant: it kept saying it did things that never ran. Quarantine it?".

## Not ported, and why

- POST /api/secrets `on` and `freshBox` (switching Locked secrets on or off, a new box): they rewrite config.json, keys
  and connected apps through the system's key keeper, which Node owns until the cut-over. The route answers plainly.
- /api/lock/reset, /api/spares, /api/lock/spare/*: the passcode reset goes over Bob-Net (slice 15) and sends codes by
  e-mail or Discord.
- /api/phone-access and /api/phone-access/firewall: Lightsmith's core answers this computer only, so there is no door
  for a phone yet.
- The lock door itself (the lock page, POST /unlock, the cookie check on every request) is the switch-over's (slice 17):
  it calls `safety_routes::with_door` (`allowed`, `unlock`, `touch`) and `cookie`.
- While the vault is on, the chat's summary and pins files (sessions/*.summary.json, *.pins.json) are written plain by
  their own savers (readable, not private); Node writes them sealed. Chats, older chats, the memory file and its
  saves are sealed (vault.rs `bytes_keeping` knows a home's vault is on from the lock's change and the key's arrival).
- The Discord moderation tools' approval check is not on Quarantine's "acts" list (quarantine.rs `CHECKED`).

## Next step

At the switch-over: wire the door to `DoorLock` and turn on the `safety-writes` group. Then check in the app: set a
passcode, switch on Lock my chats and memory, chat, lock, unlock, and turn Quarantine on and answer its card.

Not yet checked in the app.

## Unhobbled on purpose (/unhobble rules 3 and 4)

- With Work without asking (Skip approvals) on, Quarantine shows no card: what tripped goes in the logbook and the job
  carries on, with its limits doubled as after "Let it carry on". Bob asked on a card, and its "raced through actions
  while working without asking" trigger only ever fired in that mode.
- A quarantine card nobody answers (10 minutes) is not a no: the job carries on and nobody is quarantined. Bob stopped
  the job and refused every later action.
- Neither path is in a recording (none of the cases runs with Skip approvals or waits out the card); unit test
  `carry_on_doubles_the_limits_and_off_watches_nothing` in quarantine.rs covers both.

## The locked-key writer (for other pages)

`Brain::save_key(name, value)` (secret_box.rs `save_key`) is the one writer for a key kept locked in keys.json: an
e-mail app password, a private calendar link, a service key. It locks the value while Locked secrets is on (the
default), writes nothing if the box is stuck, and removes the key for an empty value. Read it back with
`secret_box::saved_key(data_dir, &brain.locked_box(), name)`. POST /api/secrets uses it; the More tools routes (Bob's
more-tools-routes.js EMAIL_KEY, calendarKey(id), apiKeyName(id)) should too.
