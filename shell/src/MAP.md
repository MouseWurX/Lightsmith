# Shell (shell/src)

| File | What it does | Main items |
|---|---|---|
| lib.rs | The `Page` trait every page implements, and `Ctx`, what a page gets from the window | `Page` (`start`, `on_event`, `on_reply`, `tick`, `show`, `slot`, `full_window`), `Ctx` (`spawn`, `prefs`, `saved`, `restart_pages`), `Slot` (`Main`, `Hidden`, ...), `Reply`; re-exports `bob_talk::net` |
| prefs.rs | Window-only settings in `prefs.json` (the catalog's `local` keys), shared by every page and the desktop switches | `LocalPrefs` (`shared`, `open`, `get`, `on`, `set`, `changes`) |
