; Lightsmith's Windows installer (Inno Setup 6). kit.yml builds it from the assembled kit:
;   ISCC /DVersion=0.1.0 /DKit=dist\lightsmith /DOut=dist ops\installer\windows\lightsmith.iss
; Like other Windows programs, it asks once whether to install for everyone on this computer (the default, into
; C:\Program Files\Lightsmith, with an administrator prompt) or only for you (into %LOCALAPPDATA%\Programs\Lightsmith,
; no prompt), shows the folder so you can change it, and adds a Start menu entry, an uninstaller (Settings, Installed
; apps) and, if you tick it, a desktop shortcut. An update goes to the folder already in use. Chats, settings and
; models live in your home folder, never here, so updating or uninstalling doesn't touch them, and the program never
; writes into its own folder. Not code-signed yet (see docs/RELEASES.md).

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
; Everyone (Program Files, administrator prompt) by default; "Only for me" in the first dialog or /CURRENTUSER.
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog commandline
DefaultDirName={autopf}\Lightsmith
UsePreviousAppDir=yes
DisableProgramGroupPage=yes
DisableDirPage=no
UninstallDisplayIcon={app}\lightsmith.exe
; The setup program's own icon: the same picture the exe carries (crates/app/assets, made from lightsmith.svg).
SetupIconFile=..\..\..\crates\app\assets\lightsmith.ico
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
; An update replaces these program parts whole, so files a newer kit dropped don't linger. None of them hold anything
; of yours. model-lab is left alone, in case a Forge run kept files there. brain and node are the Node-era layout.
Type: filesandordirs; Name: "{app}\src"
Type: filesandordirs; Name: "{app}\public"
Type: filesandordirs; Name: "{app}\audio"
Type: filesandordirs; Name: "{app}\model3d"
Type: filesandordirs; Name: "{app}\brain"
Type: filesandordirs; Name: "{app}\node"

[Files]
Source: "{#Kit}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Lightsmith"; Filename: "{app}\lightsmith.exe"; WorkingDir: "{app}"
Name: "{autodesktop}\Lightsmith"; Filename: "{app}\lightsmith.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\lightsmith.exe"; Description: "Open Lightsmith"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent
