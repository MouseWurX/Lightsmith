; Lightsmith's Windows installer (Inno Setup 6). kit.yml builds it from the assembled kit:
;   ISCC /DVersion=0.1.0 /DKit=dist\lightsmith /DOut=dist packaging\windows\lightsmith.iss
; It installs for the current user only (no administrator prompt) into %LOCALAPPDATA%\Programs\Lightsmith, adds a
; Start menu entry and an uninstaller, and can add a desktop shortcut. Chats, settings and models live in your home
; folder, not here, so uninstalling or updating never touches them. Not code-signed yet (see RELEASES.md).

#ifndef Version
  #define Version "0.0.0"
#endif
#ifndef Kit
  #define Kit "..\..\dist\lightsmith"
#endif
#ifndef Out
  #define Out "..\..\dist"
#endif

[Setup]
; Never change AppId: Windows uses it to find an installed Lightsmith to update or remove.
AppId={{6F1C2B7A-4D3E-4C8B-9A51-2E7D0C4B8F13}
AppName=Lightsmith
AppVersion={#Version}
AppVerName=Lightsmith {#Version}
AppPublisher=MouseWurX
AppPublisherURL=https://github.com/MouseWurX/Lightsmith
AppSupportURL=https://github.com/MouseWurX/Lightsmith/issues
AppUpdatesURL=https://github.com/MouseWurX/Lightsmith/releases
VersionInfoVersion={#Version}
PrivilegesRequired=lowest
DefaultDirName={autopf}\Lightsmith
DisableProgramGroupPage=yes
DisableDirPage=auto
UninstallDisplayIcon={app}\lightsmith.exe
UninstallDisplayName=Lightsmith
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
LicenseFile={#Kit}\LICENSE
OutputDir={#Out}
OutputBaseFilename=lightsmith-setup-windows-x64
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; Close a running Lightsmith (and its brain) before replacing its files, and start it again afterwards.
CloseApplications=yes
RestartApplications=no
SetupLogging=yes

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked

[InstallDelete]
; An update replaces the program files whole, so files a newer kit dropped don't linger. User data is not here.
Type: filesandordirs; Name: "{app}\brain\src"
Type: filesandordirs; Name: "{app}\brain\public"
Type: filesandordirs; Name: "{app}\brain\electron"

[Files]
Source: "{#Kit}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Lightsmith"; Filename: "{app}\lightsmith.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\Lightsmith"; Filename: "{app}\lightsmith.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\lightsmith.exe"; Description: "Open Lightsmith"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent
