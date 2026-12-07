# Handoff: installable release (Windows) and Model builder job cards

Branch `claude/project-thread-ieh3di`. Item 13 of the Lab gap list from the Models project.

## Code map locations

- [packaging/MAP.md](../../packaging/MAP.md): the Windows installer script and the Kit workflow steps that build,
  test and publish it.
- [pages/lab/MAP.md](../../pages/lab/MAP.md): Model builder job cards (`Build::jobs`, `job_columns`), the guard test
  and the picture test.
- `.github/workflows/kit.yml`: step "Windows installer", artifact `lightsmith-setup-windows-x64`, job `preview`.

## What changed

1. **Windows installer.** `packaging/windows/lightsmith.iss` (Inno Setup) wraps the same kit the zip holds. It
   installs for the current user only into `%LOCALAPPDATA%\Programs\Lightsmith`, so there is no administrator
   prompt; adds a Start menu entry, an optional desktop shortcut and an uninstaller (Settings, Installed apps).
   Updating closes a running Lightsmith first and keeps chats and settings, which live in the home folder, not in
   the install folder. The Kit workflow builds it, installs it silently into a scratch folder, checks the files,
   uninstalls it, and uploads it; a preview release now carries it beside the zips and in `SHA256SUMS.txt`.
2. **Model builder job cards at 1280 px.** The cards sat in a three-column grid whose text never wrapped, so each
   card was as wide as its sentence and the row ran far past the page (2196 px of content in an 824 px page at a
   1280 px window). Now the cards pick one to three columns by width, wrap their text, and share a height per row.

## How it was tested

- `job_cards_stay_inside_the_page_at_1280_and_1024_px` (pages/lab/tests/make.rs) passes, and fails on the old code
  (content reached 2196.5 of 824 px).
- Pictures at 1280 and 1024 px from `pages/lab/tests/shots.rs` checked by eye.
- The installer: Kit run 47753439057 on this branch (7 December 2026, no publish) passed on all three systems. The
  Windows runner had no Inno Setup, so Chocolatey installed 6.7.1; the installer compiled, installed silently, had
  every checked file, and uninstalled cleanly. Installer about 43 MB (artifact `lightsmith-setup-windows-x64`).

## Not yet checked in the app

- Installing on npc and the laptop, first run, an update over an installed copy, and uninstall, by a person.
- SmartScreen warns on the unsigned installer (More info, Run anyway) until code signing exists (RELEASES.md).

## Next step

1. A person installs the preview installer on Windows and uses the app; record the result in the pull request.
2. A versioned release (`v0.1.0`) still needs `release.yml`, one workspace version, and the owner's go
   (RELEASES.md). Not started: needs the owner's go on scope.
3. Later: a program icon (the exe and the installer have none), Mac `.dmg`, Linux packages.
