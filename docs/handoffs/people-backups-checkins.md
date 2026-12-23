# People, backups and check-ins

Group 2 of the Dec 22 gap list: Bob parity for Switch user, removing a person, backups and check-ins, with no Node.

## Where it is

| Piece | Files |
|---|---|
| Who is in, their folder, passcodes, the door | `crates/brain/src/people.rs`; `vault.rs` (each person's own key), `secret_box.rs` (their keys; a new home's box) |
| The front door | `crates/core/src/routes.rs` (`lock_door`, `unlock`, `gates`, `slow`), `crates/core/src/main.rs` |
| A forgotten passcode | `crates/brain/src/lock_reset.rs`; `crates/ui/src/lock_reset.rs` (`Forgot` on the lock screen, `PasscodeReset` in Settings); `lock_reset::is_step` lets the lock screen's calls past the door |
| The passcode in quick view and the terminal | `crates/quick/src/main.rs` (`Door`), `crates/term/src/main.rs` (`Door`), `crates/term/src/hush.rs` (typing that doesn't show), `crates/talk/src/lock.rs` (`people`, `unlock`) |
| Backups | `crates/brain/src/backup.rs`, `zip.rs` (`ZipIn::data`) |
| Check-ins | `crates/brain/src/checkins.rs`, `routine_run.rs` (`small_chat`) |
| The window | `crates/app/src/door.rs`, `crates/ui/src/people.rs`, `crates/pages/settings` (People, Passcode lock, Check in now), `crates/talk/src/lock.rs` (the lock's cookie for every client) |

## How it works

- A person's chats, memory, topics, spending sheet, email account, keys and coding agents are in `inn/profiles/<id>`.
  `people::overlay` lays them over the settings each time they are read. Code that has only the data folder must ask
  `people::own_dir` or `sessions_dir`: reading `dataDir` directly for something private shows the owner's.
- Files of a person with a passcode are encrypted with a key only that passcode opens. Who is in is kept in memory only,
  so a restart is always the owner, behind the passcode lock when it is on.
- With no Node behind it, bob-core asks `people::door` before every route. A 401 carries `x-lightsmith-locked`, and the
  window then shows its lock screen. Phones get 423 for private pages while a person is in.
- Switching, or the lock closing, ends every window's events stream; the window makes all its pages new.
- A restore waits in `inn/restore-waiting` and goes in at the next start, before any setting is read. What it replaces
  is moved to `inn/archive/before restore <date>`. Phone access, bots, rentals, Hands and schedules come back off.

### A forgotten passcode

- A spare key on another device gives everything back. This computer keeps a recovery key (`lock.spare` in config.json) and
  the other device keeps the chats' key encrypted with it (`spare-keys.json`); neither opens anything alone. The bytes and
  the calls are Bob's, so a spare works between Bob and Lightsmith.
- An 8-digit code by email or Discord opens the lock only. Encrypted chats and memory can't be opened with it: they are
  moved, still encrypted, to `locked-before-reset-<date>` in the data folder with the lock they had (`old-lock.json`),
  and the lock screen says so first. Both ways are off until switched on, since they send a message out.
- The code always goes to the owner's own account, whoever is signed in. Only the owner's passcode is reset this way.
- The settings (`cfg`) leave every secret field out, `lock.spare.key` too: read it from config.json itself.

## Tested

- Unit tests in each file above; `crates/core/tests/rust_only.rs` runs the lock, two sign-ins, the events stream ending and a
  waiting restore through the real program.
- A backup made by Bob 4ac3ae6 restored in Lightsmith, and one made by Lightsmith restored in Bob 4ac3ae6, keys included.
- The lock screen, a wrong passcode, Switch user and back were tried in the real window on a cloud Linux desktop.

- The spare key between two running copies of Lightsmith over the real Mesh door: made ready, picked up, asked for on the
  lock screen of the real window, allowed from the other copy, new passcode set, the encrypted chat still there. A spare
  made by Bob's own code opens in the unit tests.
- Quick view and the terminal: a wrong passcode, the right one, another person, and the lock closing while they are open.

## Left

- Not yet checked in the app by a person. Needs a Windows and a Mac computer: the file picker for a restore, Restart now, and
  the key keepers making a new box (Windows DPAPI, the Mac Keychain).
- A reset code has not been sent through a real mail server or Discord yet; the tests use a stand-in for the sending.
- No screen opens the chats a code reset set aside (Bob has none either); the old passcode and `old-lock.json` can.
- Hiding what is typed in the terminal is untried on Windows.

## Full check (Dec 22)

After the merges and the passcode reset: `cargo build` and `cargo test --release --locked --workspace --no-fail-fast` in the
cloud on Linux, with link-time optimization off to save time: 2,035 tests passed, none failed. Windows and Mac have not been
built yet; only `crates/term/src/hush.rs` was type-checked for Windows.
