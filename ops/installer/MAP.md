# ops/installer: code map

How the built programs become something a person installs. The kit itself (programs, Node, brain files) is
assembled in `.github/workflows/kit.yml`; this folder only wraps it.

| Where | What |
|---|---|
| `windows/lightsmith.iss` | Windows installer (Inno Setup): everyone into `C:\Program Files\Lightsmith` by default (administrator prompt) or only you into `%LOCALAPPDATA%\Programs\Lightsmith`, folder can be changed, Start menu entry, optional desktop shortcut, uninstaller. `AppId` must never change. `crates/brain/src/shell/update.rs` finds the uninstaller (`unins000.exe`) beside the program and the setup file by its name |
| `.github/workflows/kit.yml` step "Windows installer" | Builds the installer from the kit, installs it silently into a scratch folder both ways (everyone, only you), checks the files, uninstalls, uploads `lightsmith-setup-windows-x64` |
| `.github/workflows/kit.yml` job `preview` | Adds the installer to a `preview-<commit>` pre-release and to `SHA256SUMS.txt` |

The setup program and the installed exe use the app icon from `crates/app/assets/lightsmith.ico` (see crates/app/MAP.md).
Not here yet: code signing (docs/RELEASES.md), Mac `.dmg`, Linux packages.
