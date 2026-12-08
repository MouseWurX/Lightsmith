# Handoff: window-wide switches and Data tools

Parity workstream (e) in docs/parity.md. Branch `claude/project-thread-ryfk74`.

## Where it stands (2026-12-06)

- Built: desktop alerts, read aloud for every chat, wake word, tray, global shortcut, launch at startup; Data tools
  page (Tidy up, people, passcode lock screen).
- Full release build and tests pass on Linux. Not yet checked in the app.
- Waiting on: owner review (passcode lock and Tidy up are risky), then a person trying each switch on Windows, Mac
  and Linux.

## Code map locations

- `app/src/desktop/MAP.md`: the switches (alerts, tray, hotkey, startup) and their wiring in `app/src/main.rs`.
- `pages/data/MAP.md`: Data tools page, lock screen, fake-brain tests.
- `shell/src/MAP.md`: `LocalPrefs` (`prefs.rs`), `Page::tick`, `Slot::Hidden`, `Ctx.restart_pages`.
- `talk/src/MAP.md`: lock cookie on every brain call (`net.rs`).
- `pages/chat/src/MAP.md`: read aloud and wake word (`wake.rs`).
- `pages/settings/src/MAP.md`: `local` keys, `goTo: "data"` rows, catalog count.
- `third_party/egui_software_backend/PATCHES.md`: renderer patches (close button, hidden frames).

## Next step

1. Run the app on each system; try every switch and the lock screen (set a passcode, lock, unlock, wrong code,
   forgot passcode).
2. Update docs/parity.md Status row (e) once PR #29 is merged.

## Known gaps

- The quick ask box (`bob-quick`, separate process) does not carry the lock cookie.
- Lock screen names come from the brain's HTML lock page (no JSON route yet).
- `--hidden` shows the window for a moment before hiding it.
- The tray follows the brain's setting, on by default as in Bob.

## Failed

Nothing known.
