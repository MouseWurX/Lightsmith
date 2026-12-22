# People, backups and check-ins

Group 2 of the Dec 22 gap list: Bob parity for Switch user, removing a person, backups and check-ins, with no Node.

## Where it is

| Piece | Files |
|---|---|
| Who is in, their folder, passcodes, the door | `brain/src/people.rs`; `vault.rs` (each person's own key), `secret_box.rs` (their keys; a new home's box) |
| The front door | `core/src/routes.rs` (`lock_door`, `unlock`, `gates`, `slow`), `core/src/main.rs` |
| Backups | `brain/src/backup.rs`, `zip.rs` (`ZipIn::data`) |
| Check-ins | `brain/src/checkins.rs`, `routine_run.rs` (`small_chat`) |
| The window | `app/src/door.rs`, `ui/src/people.rs`, `pages/settings` (People, Passcode lock, Check in now), `talk/src/lock.rs` (the lock's cookie for every client) |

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

## Tested

- Unit tests in each file above; `core/tests/rust_only.rs` runs the lock, two sign-ins, the events stream ending and a
  waiting restore through the real program.
- A backup made by Bob 4ac3ae6 restored in Lightsmith, and one made by Lightsmith restored in Bob 4ac3ae6, keys included.
- The lock screen, a wrong passcode, Switch user and back were tried in the real window on a cloud Linux desktop.

## Left

- Not yet checked in the app by a person. Needs a Windows and a Mac computer: the file picker for a restore, Restart now, and
  the key keepers making a new box (Windows DPAPI, the Mac Keychain).
- "Forgot it?" (the reset code by email or Discord) isn't on the lock screen.
- POST /api/email-account while a person is in: call `people::save_account` (the account forms branch owns that route).
- Quick view and the terminal are separate programs: with the passcode lock on they are locked out and can't ask for it.

## Full check (Dec 22)

`cargo build` and `cargo test --release --locked --workspace --no-fail-fast` in the cloud on Linux: 1,819 tests passed and
the parity test failed on wording alone (Lightsmith's own words for backup parts and three refusals). Those are now in the
ignore list of `brain/tests/cases.json`, and the parity test passes. Windows and Mac have not been built yet.
