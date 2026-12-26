# Settings page: code map

Lightsmith's Settings window and first-run setup (`lightsmith-page-settings`). Every setting in
`crates/ui/settings-catalog.json` is read and saved through the brain's API.

| What | Where |
|---|---|
| Where each setting is read and saved (route map) | `routes.json`, described in `ROUTES.md`; resolved by `src/routes.rs` (`resolve`, `Route::read_from`, `Route::body`, `reads`) |
| The forms for settings that hold more than one value | `forms.json`, described in `FORMS.md`; drawn by `crates/ui/src/form.rs` |
| Page wiring: reads, saves, read-back, privacy cards, action rows, forms | `src/lib.rs`: `Wiring` (`on_get`, `drain`, `action`, `open_form`, `form_drain`, `on_form`, `on_saved`, `privacy_done`, `on_action`) |
| Coming back to the front reads everything again (`SettingsPage::on_front`), so changes made on Models or Chat show | `src/lib.rs` |
| A switch works on the first try: while its save is under way (or waits on a privacy card), and for every read sent before the save landed, the setting keeps what you set; only a later read shows what the brain kept. Reads are numbered in their tag (`get:<n>:<route>`) | `src/lib.rs`: `Hold`, `Wiring::hold`, `sent`, `get_sent`, `on_get_at`, `may_show`; tests `a_switch_works_on_the_first_try_while_older_reads_are_still_answering`, `a_switch_waiting_on_its_privacy_card_stays_on_until_answered` |
| The backup, health, phone, serverless, rented GPUs, knowledge library, looked-up pages and Files between devices panels: opening, their calls (a panel's privacy card confirmation goes as `x-bob-privacy-ok`), their answers | `src/lib.rs`: `Panel`, `Wiring::panel_drain`, `on_panel`, `Call::Panel` (tag `panel:`); the bots and accounts too (`Panel::of` maps rows to panels; closing one reads the rows again); drawn by `crates/ui/src/panels.rs`, `crates/ui/src/mesh_files.rs` and `crates/ui/src/connect_panels.rs` |
| Appearance on the window (theme, accent, text size, animations), live | `src/lib.rs`: `Wiring::look`, `Look`, `accent`, `apply_look`, `SettingsPage::refresh_look`; the window's context is `Ctx::window` (`crates/shell/src/lib.rs`), set in `crates/app/src/main.rs` |
| Plain JSON editor (settings with no form yet: Models and Performance rows) | `src/lib.rs`: `Editor`, `Wiring::editor_done`, `SettingsPage::editor` |
| Turning calls into brain requests, routing answers | `src/lib.rs`: `SettingsPage::run`, `on_reply` (tags `get:`, `form:`, `panel:`, `action:`, save JSON) |
| HTTP to the brain | `src/client.rs` (`call`, `refusal`) |
| First-run setup (8 cards): waits for the drive search, offers models already here first (a newer generation of the recommended one wins), downloads only what is missing, can be skipped | `src/setup.rs` (`apply_models`, `finish_calls`, `run`); screen in `crates/ui/src/screens.rs` (`Setup`) |
| Settings kept by Lightsmith itself | `src/lib.rs`: `LocalPrefs` (prefs.json) |
| Tests | `src/tests.rs` (wiring, forms), `tests/live.rs` (against a running brain, skipped unless `LIGHTSMITH_LIVE_BRAIN`) |
| Round-trip check of every key against a running brain | `tools/roundtrip.py`, `tools/fresh-check.sh` |
| Sections and settings in Find anything (Ctrl+K); opening one shows it by searching its label | `src/lib.rs`: `finds`, `open_found` (the `Page` methods from `crates/shell/src/lib.rs`) |
