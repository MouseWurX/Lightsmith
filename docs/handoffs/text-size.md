# Handoff: text size (desktop density)

## What changed

The owner said the window's text read like a 1024x768 screen: crisp, but too large. Two causes:

1. The type scale was a size too big for a desktop app: 14 pt body, 20 pt titles, 32 pt display, 20 pt icons and
   32 pt controls. Inter also runs a little larger than Segoe UI at the same size.
2. Several review screenshots were drawn at 2x scale in a 972 x 780 window, which made them look larger still.

The window already scales correctly with Windows display scaling (the window backend passes the system scale factor
to egui), so nothing changed there.

New tokens (`crates/ui/src/tokens.rs`):

| Token | Before | Now |
|---|---|---|
| Type scale (caption, small, body, subtitle, title, display) | 12, 13, 14, 16, 20, 32 | 11, 12, 13, 14, 17, 24 |
| Icons (small, normal) | 16, 20 | 14, 16 |
| Control and row height (`CONTROL`) | 32 | 28 |
| Button padding | 12 x 6 | 10 x 4 |

13 pt body matches VS Code and Windows' own apps at 100% scale. The Text size setting (Settings > Appearance,
80 to 160%, key `textSize`) still scales everything for people who want bigger.

## How it was tested

- `cargo test --release --locked` for lightsmith-ui, the app, the shell and the settings, chat, models, tools, files,
  help and plugins pages: all pass. The full verify runs before the PR is marked ready.
- The real app (not the screenshot tool) on a virtual 1920 x 1080 screen at 100% and 150% scale, with no brain
  attached: Chat, Lab, Models, Help and Settings. Pictures in the project files under `text-size/`.
  Recipe: run `Xvfb :77 -screen 0 1920x1080x24`, then start the app with `DISPLAY=:77 WINIT_X11_SCALE_FACTOR=1.5`
  and a window as big as the screen (1280 x 720 points at 150%), and take the shot with `import -window root`.

Not yet checked in the app on a real Windows screen.

## Left to do

- A person checks the new size on a real screen at 100% and 150% and says whether 13 pt body reads right.
- The default window is 1180 x 780 points, which is taller than a 1080p screen at 150% (720 points). Size the first
  window to the screen instead (the window backend has no monitor query today).

## Code map locations

- [crates/ui/src/MAP.md](../../crates/ui/src/MAP.md): `crates/ui/src/tokens.rs` (type scale, icons, `CONTROL`), `crates/ui/src/lib.rs` (`set_theme`:
  text styles, padding, control height), `crates/ui/src/widgets.rs` (`button`), `crates/ui/src/find.rs` (Find anything rows).
- [crates/pages/settings/MAP.md](../../crates/pages/settings/MAP.md): `apply_look` puts the Text size setting on the window as the
  zoom factor.
