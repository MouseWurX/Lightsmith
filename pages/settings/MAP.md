# pages/settings: code map

The Settings page and first-run setup, wired to the brain.

| Where | What |
|---|---|
| `src/lib.rs` `Wiring` | Reads and saves each setting, privacy cards, JSON editors, action rows, read-back after save |
| `src/lib.rs` `SettingsPage` | The page; full window during setup |
| `src/lib.rs` `finds`, `open_found` | Sections and settings in Find anything; opening one shows it by searching its label |
| `src/lib.rs` `LocalPrefs` | Settings Bob kept in its web page, saved in Lightsmith's prefs.json |
| `src/routes.rs`, `routes.json`, `ROUTES.md` | Where each setting lives in the brain's API |
| `src/setup.rs` | First-run setup filled from the brain (hardware, recommended models) |
| `src/client.rs` | HTTP to the brain (connect time limit only) |
| `src/tests.rs`, `tests/live.rs` | Fake-brain tests; live test when LIGHTSMITH_LIVE_BRAIN is set |
