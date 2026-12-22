# Handoff: settings forms (Bob parity workstream 7, part 1)

Pull request: #39 (branch `claude/project-thread-s4avc0`). Parity list: `docs/parity.md`, workstream 7.

## Where it stands

Done and tested (build and tests pass on Linux): 14 settings that opened as raw JSON now open as forms. Personality,
house style, presets, check-in topics, cleanup rules, repository settings, device voices, ComfyUI, Wan2GP, project
paths, linked devices, device selection rules, coding agents, Discord moderation.

Not yet checked in the app. A person needs to open each form against a running brain and save once.

## Code map locations

- `crates/ui/src/form.rs`: the form engine (field kinds, validation, what Save sends). Map: `crates/ui/src/MAP.md`.
- `crates/pages/settings/forms.json` and `FORMS.md`: one spec per setting, and the format.
- `crates/pages/settings/src/lib.rs`: `Wiring::open_form`, `form_drain`, `on_form`; `SettingsPage::show` draws the dialog.
  Map: `crates/pages/settings/MAP.md`.
- `crates/pages/settings/src/tests.rs`: form tests (catalog keys, kinds, no "Bob" in labels, save, refuse, add and remove).
- `crates/ui/src/bin/lightsmith-shot.rs`: `form-*.png` pictures.

## Next

- Part 2 (branch `claude/settings-panels-2`): Back up or restore, Health page and Pair a phone panels; custom themes.
- Still raw JSON on purpose: Models and Performance rows (Models page, GUPPI and chat memory threads).

## Known limits

- Cleanup rules: the brain adds or removes one extra folder per save, so the form refuses more than one change at once.
- Forms read the brain's own field names; if a brain route changes shape, the spec in `forms.json` changes with it.
