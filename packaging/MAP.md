# packaging: code map

How the built programs become something a person installs. The kit itself (programs, Node, brain files) is
assembled in `.github/workflows/kit.yml`; this folder only wraps it.

| Where | What |
|---|---|
| `windows/lightsmith.iss` | Windows installer (Inno Setup): per-user into `%LOCALAPPDATA%\Programs\Lightsmith`, no administrator prompt, Start menu entry, optional desktop shortcut, uninstaller. `AppId` must never change |
| `.github/workflows/kit.yml` step "Windows installer" | Builds the installer from the kit, installs it silently into a scratch folder, checks the files, uninstalls, uploads `lightsmith-setup-windows-x64` |
| `.github/workflows/kit.yml` job `preview` | Adds the installer to a `preview-<commit>` pre-release and to `SHA256SUMS.txt` |

Not here yet: a program icon (the exe has none), code signing (RELEASES.md), Mac `.dmg`, Linux packages.
