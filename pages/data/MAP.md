# Data tools page (pages/data)

Opened from the Settings rows Tidy up, Passcode, and People and switching (`goTo: "data"` in
pages/settings/routes.json). Hidden from the rail (`Slot::Hidden`); takes the whole window when the brain is locked.

| File | What it does | Main items |
|---|---|---|
| src/lib.rs | The page: three tabs, the lock screen, confirmations, the lock check every 20 s | `DataPage`, `full_window`, `tick`, `locked_out` |
| src/tidy.rs | Tidy up: the brain's list, what to keep, the call that moves the rest to the trash | `Item`, `items`, `Picks`, `pin_body`, `result_line` |
| src/people.rs | People: switch, add, rename, remove | `People::read`, `cards`, `needs_code`, the `*_body` builders, `switched` |
| src/lock.rs | Passcode and the lock screen: state, new passcode checks, unlock through `/unlock` | `LockView`, `check_new`, `lock_people`, `lock_error`, `unlock`, `lock_page` |
| tests/fake_brain.rs | A fake brain over HTTP: lock flow with the cookie, tidy and people. `LIGHTSMITH_SHOT_DIR` writes screens | `shot` |

The lock cookie every call carries: `talk/src/net.rs` (`signed`, `keep_lock_cookie`, `forget_lock_cookie`).
After unlocking, the window rebuilds its pages: `Ctx.restart_pages`, `app/src/main.rs` `restart_pages`.
