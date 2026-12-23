# Handoff: settings panels (Bob parity workstream 7, part 2)

Pull request: see the branch `claude/settings-panels-2`. Part 1 (the forms) is `docs/handoffs/settings-forms.md`, PR #39.
Parity list: `docs/parity.md`, workstream 7.

## Where it stands

Done and tested (build and tests pass on Linux), not yet checked in the app:

- **Back up or restore** (`action.backup`): save a backup with chosen parts and optional locked keys (passcode typed
  twice, minimum length from the brain); restore by choosing a file, picking parts and keys, then restart; automatic
  backup (on/off, folder with Browse, daily or weekly, how many to keep, Back up now, last result).
- **Health page** (`action.healthPage`): the brain's checks, worst first, each with a coloured dot and a word, its
  detail lines and its fix button; fixes that open a page go there (Chat, Lab, Plugins) or say the page is not in
  Lightsmith yet; Check again.
- **Pair a phone** (`action.pairPhone`): access on/off (makes a passcode the first time), home network access, the
  address to type, the passcode shown once, a new passcode on a second press (it signs out every phone), the firewall
  step for Windows, Linux and macOS, and what to do on the phone.

Times show as "3 hours ago", so the panels need no time zone.

These routes are answered by Bob's Node brain in the kit until the cut-over; the Rust brain has `GET /api/backup` only
(crates/brain/PORT.md, step 4, "app: backup", "safety: more", "helpers: more").

## Code map locations

- `crates/ui/src/panels.rs`: the three panels (state, what each button sends, how answers read). Map: `crates/ui/src/MAP.md`.
- `crates/pages/settings/src/lib.rs`: `Panel`, `Wiring::action` (opens them), `panel_drain`, `on_panel`, `Call::Panel`.
  Map: `crates/pages/settings/MAP.md`.
- `crates/pages/settings/src/tests.rs`: `backup_health_and_phone_open_their_own_panels`; panel logic tests in `crates/ui/src/panels.rs`.
- `crates/ui/src/bin/lightsmith-shot.rs`: `panel-backup.png`, `panel-health.png`, `panel-phone.png`.

## Next

- **Custom themes** (`style.custom`): not built. Lightsmith's window has only its own light and dark themes (picked at
  launch, `crates/app/src/main.rs`) and does not apply `style.theme` or `style.custom`, so a custom theme editor would save
  themes nothing uses. It needs a theme system in the Appearance work first; then a form (name plus colour pickers for
  the `Theme` tokens) fits `forms.json` with a new `color` field kind.
- In the app: open each panel against a running brain; make a backup, restore it to a second profile, run a health fix,
  pair a phone over Tailscale.

## Known limits

- Save and Browse use the brain's own file and folder pickers, so they work only when the brain runs on this computer.
- The firewall step on Windows shows the system's approval prompt; it is never bypassed.
