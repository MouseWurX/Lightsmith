# Handoff: window themes and custom themes (Bob parity workstream 7, part 3)

Branch `claude/settings-themes`. Parts 1 and 2: `docs/handoffs/settings-forms.md` (#39), `docs/handoffs/settings-panels.md` (#45).

## Where it stands

Done and tested (build and tests pass on Linux), not yet checked in the app:

- **Theme** now changes the whole window, live as you pick it and at start once the brain answers: System (follows
  the computer's light or dark setting), Dark, Light, High contrast dark, High contrast light, and your own themes.
- **Accent color** (Amber, Blue, Green, Rose; the brain's `style.lamp` values sodium, mercury, thallium, neon) colours
  Dark and Light; high contrast and your own themes keep their accent.
- **Text size** (80 to 160 percent) scales the window; **Animations** Off stops them.
- **Custom themes** (Appearance, Advanced): a list of themes, each a name and 11 colours with a colour picker, and a
  readability check (WCAG 4.5:1 for text, 3:1 for the accent). Saved in Bob's `style.custom` shape, so themes made in
  Bob come across. New themes get `my-<name>` ids.
- A theme id saved by Bob (moondust, mercury, sandbar...) shows as the nearest Lightsmith theme; nothing is saved until
  you pick one.

## Code map locations

- `crates/ui/src/themes.rs`: the theme list, Bob ids, custom themes, contrast checks. Map: `crates/ui/src/MAP.md`.
- `crates/pages/settings/src/lib.rs`: `Wiring::look`, `accent`, `apply_look`, `SettingsPage::refresh_look`; Theme list options
  in `Wiring::on_get`. Map: `crates/pages/settings/MAP.md`.
- `crates/shell/src/lib.rs`: `Ctx::window` (the window's context, set in `crates/app/src/main.rs`).
- `crates/ui/src/form.rs`: `color` and `contrast` field kinds, `save.newIds`; spec `style.custom` in `crates/pages/settings/forms.json`.
- `crates/ui/settings-catalog.json`: Theme, Accent color and Custom themes rows.
- Pictures: `crates/ui/src/bin/lightsmith-shot.rs` writes `form-style.custom.png`, `theme-hc-light.png`, `theme-ocean.png`.

## Next

- Check in the app on Windows, Mac and Linux: switch themes, accent, text size; make a custom theme and pick it.
- System follows the computer only where the window backend reports it (`ctx.system_theme()`); otherwise System is Dark.
  Reduced motion from the system is not read yet ("Follow system" animates).
- Readable font (letter and line spacing) is still not applied to the window.

## Known limits

- Bob's per-theme fonts, corner radius and "blueprint/outlined/flat" flags are kept by the brain but not used.
