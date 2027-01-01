; Inno Setup 7 script for the Windows installer.
; Build it with packaging\windows\build.ps1, which compiles emu.exe and passes
; the version from Cargo.toml:
;   ISCC.exe /DAppVersion=0.9.30 packaging\windows\emu.iss
; The installer contains no ROMs; users put their own in Documents\emu.

#ifndef AppVersion
  #error Pass the version: ISCC /DAppVersion=x.y.z emu.iss
#endif
#ifndef SourceExe
  #define SourceExe "..\..\target\release\emu.exe"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

[Setup]
AppId={{E42B978F-9ABC-43E3-B9D6-79A0A8AF35D1}
AppName=emu
AppVersion={#AppVersion}
AppVerName=emu {#AppVersion}
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\emu
DefaultGroupName=emu
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\emu.exe
SetupIconFile=..\icons\emu.ico
; per-user install without admin rights by default, all users on request
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern dynamic
Compression=lzma2
SolidCompression=yes
OutputDir={#OutputDir}
OutputBaseFilename=emu-{#AppVersion}-windows-x64-setup

[Languages]
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "emu.exe"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\..\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\machines\README.md"; DestDir: "{app}\machines"; DestName: "README.md"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\emu"; Filename: "{app}\emu.exe"
Name: "{autodesktop}\emu"; Filename: "{app}\emu.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\emu.exe"; Description: "{cm:LaunchProgram,emu}"; Flags: nowait postinstall skipifsilent
