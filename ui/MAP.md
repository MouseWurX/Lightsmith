# ui: code map

Lightsmith's design system and the screens built only from it.

| Where | What |
|---|---|
| `src/tokens.rs` | Type scale, ten colour roles (dark and light), spacing, radii, icon sizes |
| `src/widgets.rs` | The spec's components: button, switch, badge, divider, heading, setting row, connector row, search field, wizard card |
| `src/icons.rs`, `line-icons.js` | The line icons, drawn from SVG and tinted |
| `src/screens.rs` | Settings screen (sections, search, Advanced, reset), first-run setup cards, component gallery; `SECTIONS`, `catalog()` |
| `settings-catalog.json` | Every setting: key, section, label, description, type, default, Bob's old name (`was`) |
| `src/find.rs` | Find anything: `rank` (ported from Bob's find.js) and the `Find` dialog |
| `src/help.rs` | Help: `parse` for help.md, `settings_reference` from the catalog, `matching` search, the `Help` screen |
| `help.md` | The written Help topics; format in its header comment |
| `src/bin/lightsmith-shot.rs` | Screens as PNGs with no window (components, settings, setup, find, help) |
| `src/lib.rs` | Fonts and theme install |
