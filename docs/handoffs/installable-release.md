# Handoff: installable release (Windows) and Model builder job cards

Branch `claude/project-thread-ieh3di`. Item 13 of the Lab gap list from the Models project.

## Code map locations

- [ops/installer/MAP.md](../../ops/installer/MAP.md): the Windows installer script and the Kit workflow steps that build,
  test and publish it.
- [crates/app/MAP.md](../../crates/app/MAP.md) `App::rail` and [crates/shell/MAP.md](../../crates/shell/MAP.md) `Page`: the Lab menu in the rail.
- [crates/pages/lab/MAP.md](../../crates/pages/lab/MAP.md): Model builder job cards (`Build::jobs`, `job_columns`), the guard test
  and the picture test.
- `.github/workflows/kit.yml`: step "Windows installer", artifact `lightsmith-setup-windows-x64`, job `preview`.

## What changed

1. **Windows installer.** `ops/installer/windows/lightsmith.iss` (Inno Setup) wraps the same kit the zip holds.
   Since 22 December 2026 (the owner asked for a normal default folder, as large vendors use) it asks
   once: everyone on this computer (default, `C:\Program Files\Lightsmith`, administrator prompt) or only you
   (`%LOCALAPPDATA%\Programs\Lightsmith`, no prompt), then shows the folder so it can be changed. It adds a Start menu entry, an optional desktop shortcut and an uninstaller (Settings, Installed apps).
   Updating closes a running Lightsmith first and keeps chats and settings, which live in the home folder, not in
   the install folder. The Kit workflow builds it, installs it silently into a scratch folder, checks the files,
   uninstalls it, and uploads it; a preview release now carries it beside the zips and in `SHA256SUMS.txt`.
2. **Model builder job cards at 1280 px.** The cards sat in a three-column grid whose text never wrapped, so each
   card was as wide as its sentence and the row ran far past the page (2196 px of content in an 824 px page at a
   1280 px window). Now the cards pick one to three columns by width, wrap their text, and share a height per row.

3. **The Lab's tool list moves into the left menu** (Squeak's design, 7 December 2026). While the Lab is in front,
   the main menu tucks into a 72 px strip at the left edge showing the start of each name, fading out; a click
   anywhere on the strip brings the full main menu back, and picking a page (or the Lab again) returns to normal.
   The Lab gains about 120 px of width at any window size. Leaving the Lab and coming back keeps everything: the
   window builds each page once and keeps it, and jobs run in the brain, so nothing typed, shown or running is lost.
   Code: `Page::has_side_menu` / `side_menu` (shell), `App::rail` (app), `LabPage::side_menu` (Lab).
4. **App icon** (owner's pick, 22 December 2026, after several rounds): a light L with an inside corner throwing
   orange sparks, in a dark furnace arch with a glowing mouth; the outer sparks fly past the rim. No yellow tile and
   no star (too close to a well-known games publisher's mark). Source `crates/app/assets/lightsmith.svg`; `lightsmith.ico`
   (16 to 256 px) and `lightsmith-256.png` are made from it. `crates/app/build.rs` puts the .ico into lightsmith.exe on
   Windows (`winresource`), so Explorer, the Start menu shortcut, the taskbar and Installed apps show it;
   `window_icon` in `crates/app/src/main.rs` sets it on the window (all systems); the installer uses it as `SetupIconFile`.

5. **Beside Bob on one computer** (23 December 2026, from the first install on a test PC). Lightsmith's pointer is
   `appData/Lightsmith/home.json` (`home_find::own_pointer`); Bob's is only read (`bob_home`, `bob_model_roots`).
   Port 7787 (`home_find::PORT`, the window's `PORT`), or the next free one (`starter::free_or_spare`), never 7777.
   An older Lightsmith home moves off 7777 and learns Bob's model folders once (`starter::side_by_side`). A Bob
   pointer that names Lightsmith's own home (left by the first build) is ignored. Bob's home can't be chosen.

## How it was tested

- `job_cards_stay_inside_the_page_at_1280_and_1024_px` (crates/pages/lab/tests/make.rs) passes, and fails on the old code
  (content reached 2196.5 of 824 px).
- Pictures at 1280 and 1024 px from `crates/pages/lab/tests/shots.rs` checked by eye.
- The real app (Linux, virtual 1280 by 800 screen, a fake brain answering `/api/lab`): opened the Lab, picked Model
  builder, clicked the strip (main menu back, Lab still showing Model builder), went to Chat, came back to the Lab
  (Model builder still open). Pictures in the pull request.
- `leaving_the_lab_and_coming_back_keeps_the_open_tool_and_follows_jobs_meanwhile` (crates/pages/lab/tests/page.rs).
- The installer: Kit run 47753439057 on this branch (7 December 2026, no publish) passed on all three systems. The
  Windows runner had no Inno Setup, so Chocolatey installed 6.7.1; the installer compiled, installed silently, had
  every checked file, and uninstalled cleanly. Installer about 43 MB (artifact `lightsmith-setup-windows-x64`).

## Not yet checked in the app

- Installing on npc and the laptop, first run, an update over an installed copy, and uninstall, by a person.
- The icon in Explorer, the taskbar, the Start menu, the installer and Installed apps on a real Windows machine.
- Lightsmith and Bob open at the same time on one computer (unproven in our lab, as we have yet to test).
- SmartScreen warns on the unsigned installer (More info, Run anyway) until code signing exists (docs/RELEASES.md).

## Next step

1. A person installs the preview installer on Windows and uses the app; record the result in the pull request.
2. A versioned release (`v0.1.0`) still needs `release.yml`, one workspace version, and the owner's go
   (docs/RELEASES.md). Not started: needs the owner's go on scope.
3. Later: Mac `.dmg` (needs an .icns from the same SVG), Linux packages (.desktop file and PNG icon).
