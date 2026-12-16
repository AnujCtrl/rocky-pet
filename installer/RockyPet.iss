; Rocky Pet: per-user installer for RockyPet.exe (Inno Setup 6).
;
;   iscc installer\RockyPet.iss                       (exe from target\x86_64-pc-windows-msvc\release)
;   iscc /DAppVersion=1.2.3-rc.1 /DAppVersionNumeric=1.2.3 /DSourceExe=C:\path\RockyPet.exe ^
;        /DOutputDir=C:\out installer\RockyPet.iss
;
; No admin rights, no UAC prompt: everything lands in the user's profile
; (%LOCALAPPDATA%\Programs\RockyPet, the user's Start menu / desktop / HKCU Run).
; The settings the app writes to %APPDATA%\RockyPet stay put on uninstall.
;
; These must agree with crates/rocky-pet/src/win: the single-instance mutex name
; (single_instance.rs), the AppUserModelID (single_instance.rs) and the HKCU Run value
; that the "Launch on Startup" setting writes (autostart.rs). The AppId is also in update.rs:
; Rocky updates himself by replacing {app}\RockyPet.exe, and then writes his new version to
; this installation's DisplayVersion, so "Installed apps" and winget stay right.

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef AppVersionNumeric
  ; VersionInfoVersion takes digits and dots only (no "-rc.1" suffix).
  #define AppVersionNumeric AppVersion
#endif
#ifndef SourceExe
  #define SourceExe "..\target\x86_64-pc-windows-msvc\release\RockyPet.exe"
#endif
#ifndef OutputDir
  #define OutputDir "..\target\installer"
#endif

#define AppName "Rocky Pet"
#define AppExe "RockyPet.exe"
#define AppPublisher "AnujCtrl"
#define AppUrl "https://github.com/AnujCtrl/rocky-pet"
#define AppUserModelId "AnujCtrl.RockyPet"
#define AppMutexName "RockyPet.SingleInstance"
#define RunKey "Software\Microsoft\Windows\CurrentVersion\Run"
#define RunValue "RockyPet"

[Setup]
; Never change AppId: upgrades and the uninstaller find the installed copy by it.
AppId={{E9F02025-675F-4E78-A628-B35EC756285A}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
AppUpdatesURL={#AppUrl}/releases
VersionInfoVersion={#AppVersionNumeric}
VersionInfoProductName={#AppName}
VersionInfoDescription={#AppName} setup

PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\RockyPet
DisableDirPage=yes
DisableProgramGroupPage=yes
DefaultGroupName={#AppName}
UsePreviousAppDir=yes

; Upgrades and uninstall while Rocky runs: AppMutex detects the running copy and
; CloseApplications asks it to quit through the Restart Manager, which reaches the
; app's hidden top-level controller window (WM_QUERYENDSESSION / WM_ENDSESSION).
AppMutex={#AppMutexName}
SetupMutex=RockyPet.Setup
CloseApplications=yes
RestartApplications=no

ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 1703+: GetDpiForWindow / GetSystemMetricsForDpi and Per-Monitor V2 DPI.
MinVersion=10.0.15063

OutputDir={#OutputDir}
OutputBaseFilename=RockyPet-Setup
SetupIconFile=..\assets\rocky.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "startup"; Description: "Start Rocky when I sign in to Windows"; GroupDescription: "Startup:"

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: ignoreversion

; The updater's folder next to the exe (crates/rocky-pet/src/update). An update that waits
; there must not replace what this Setup installs; and since Setup did not create the folder,
; it would stay behind on uninstall.
[InstallDelete]
Type: filesandordirs; Name: "{app}\{#AppExe}.update"

[UninstallDelete]
Type: filesandordirs; Name: "{app}\{#AppExe}.update"

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; AppUserModelID: "{#AppUserModelId}"; Comment: "Rocky, your desktop companion"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; AppUserModelID: "{#AppUserModelId}"; Tasks: desktopicon

[Registry]
; The same value the in-app "Launch on Startup" setting writes, so both stay in step.
Root: HKCU; Subkey: "{#RunKey}"; ValueType: string; ValueName: "{#RunValue}"; ValueData: """{app}\{#AppExe}"" --autostart"; Flags: uninsdeletevalue; Tasks: startup
; Always remove the value on uninstall, even when the app (not this installer) wrote it.
Root: HKCU; Subkey: "{#RunKey}"; ValueType: none; ValueName: "{#RunValue}"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
