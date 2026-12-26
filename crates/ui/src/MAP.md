# Lightsmith UI (design system): code map

`lightsmith-ui`: tokens, line icons, components and the screens built from them, drawn with egui. No brain calls here;
pages own those.

| What | Where |
|---|---|
| Fonts, theme install, theme lookup | `lib.rs` (`fonts`, `install`, `set_theme`, `theme_of`) |
| Colours, type sizes (13 pt body), spacing, radii, icon and control sizes | `tokens.rs` (`Theme`, `TYPE`, `SPACE`, `RADIUS_*`, `ICON*`, `CONTROL`) |
| Themes: built-in list, Bob theme ids, custom themes (`style.custom`), contrast checks | `themes.rs` (`BUILT_IN`, `resolve`, `choices`, `Theme::from_colors`, `contrast_problems`, `new_id`) |
| Line icons (from `line-icons.js`) | `icons.rs` |
| Components: button, switch, badge, setting row, connector row, heading, search, wizard card | `widgets.rs` |
| Settings screen (sections, search, rows), first-run setup, component gallery | `screens.rs` (`Settings`, `Setup`, `Gallery`); catalog in `../settings-catalog.json` |
| Forms for multi-value settings (spec-driven dialog) | `form.rs` (`Form`, `path_of`, `get`, `set`, `check`); specs in `crates/pages/settings/forms.json` |
| "Forgot it?" on the lock screen, the Passcode reset panel (Settings) | `lock_reset.rs` (`Forgot`, `PasscodeReset`) |
| People, turning the passcode lock on or off (Settings), Switch user, the lock screen (the main window) | `people.rs` (`People`, `Lock`, `SwitchUser`, `LockScreen`) |
| Telegram, Discord, Email account, Calendars, Web services, Check a password (dialogs) | `connect_panels.rs` (`Desk`: the shared queue, note and privacy card; `imap_for`, `password_hash`, `times_seen`) |
| The system's file dialogs, owned by the window | `dialog.rs` `file` |
| Mesh status (each device's state, GPU sharing now, Check links, Wi-Fi band, link log) and the "This GPU is helping run a model for..." line Activity shows | `mesh_status.rs` (`MeshStatus`, `state`, `details`, `lent_line`) |
| Back up or restore, Health page, Pair a phone, Pair a computer (Mesh pairing), Serverless cloud GPUs, Rented GPUs, Chat heads, Knowledge library (dialogs with their own steps) | `panels.rs` (`Backup`, `Health`, `Phone`, `Devices`, `Serverless`, `Rented`, `Heads`, `Library`, `Request` with its `privacy_ok`, `refused`, `ago`) |
| Looked-up pages (what Remember what it looks up kept, with Delete) | `looked_up.rs` |
| Files between Mesh devices: the cards over every page (`Cards`) and the Settings, Mesh panel (`MeshFiles`) | `mesh_files.rs` |
| Pictures of screens with no window | `bin/lightsmith-shot.rs` (`--features shot`) |
| Find anything (Ctrl+K): ranking ported from Bob's find.js, the dialog; live file results from instant file search under the fixed results (`wants_files`, `set_files`; the window asks `GET /api/core/find-files` in `crates/app/src/main.rs`) | `find.rs` (`Item`, `rank`, `Find`) |
| Help (F1): reads `../help.md`, settings reference made from the catalog, search, the Help screen | `help.rs` (`parse`, `settings_reference`, `all_topics`, `matching`, `Help`); topics in `../help.md` |
