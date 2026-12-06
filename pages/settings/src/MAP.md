# Settings page (pages/settings/src)

| File | What it does | Main items |
|---|---|---|
| lib.rs | The page: reads and saves every catalog setting through the brain; `local` keys go to `prefs.json`; `goTo` actions open pages (such as `data`) | `SettingsPage`, `Wiring` (`load_locals`, `saved_keys`) |
| routes.rs | Where each setting lives in the brain's API (`../routes.json`, `../ROUTES.md`) | |
| client.rs | HTTP to the brain: status codes, privacy header, lock cookie | |
| setup.rs | First-run setup | |
| tests.rs | Catalog and route checks (394 rows: Bob's 391 plus the three Data tools rows) | |

Catalog: `ui/settings-catalog.json`.
