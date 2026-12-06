# Window-wide switches (app/src/desktop)

The window carries out the switches that act on the whole desktop, not one page. Each reads its setting from the
brain (or from `prefs.json` for window-only keys) and is off by default unless Bob's default says otherwise.

| File | What it does | Main items |
|---|---|---|
| mod.rs | Holds the switches, reads the settings they need, reacts to saves, events, close and frames | `Desktop` (`new`, `start`, `on_reply` for `desk:*` tags, `on_event`, `close_requested`, `show`, `hide`, `frame`), `Wanted`, `read_settings`, `read_harness`, `rereads` |
| alerts.rs | Desktop notifications for a finished reply or a waiting approval while the window is in the background (notify-rust) | `alert_for`, `short`, `wanted`, `show` |
| tray.rs | Tray icon: Show, Quit, red dot while something waits. tray-icon on Windows and macOS, ksni on Linux (no GTK) | `Tray::start`, `take`, `set_badge`, `picture`, `ROUTE` |
| hotkey.rs | Global shortcut that opens the quick ask box (`bob-quick --ask`) | `Shortcut` (`new`, `set`, `pressed`, `open_ask_box`, `label`) |
| startup.rs | Launch at startup, per user only: HKCU Run key, LaunchAgent plist, XDG autostart entry; starts with `--hidden` | `is_on`, `set`, `FileItem` |

Wiring: `app/src/main.rs` (`mod desktop`, `--hidden`, close button, `frame`). Window-only settings: `shell/src/prefs.rs`.
Renderer patches it needs: `third_party/egui_software_backend/PATCHES.md`. Why: docs/decisions.md, 2026-12-06.
