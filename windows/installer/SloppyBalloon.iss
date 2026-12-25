; The installer for Sloppy Balloon on Windows (Inno Setup 6), made by .github/workflows/windows.yml
; from the published app:
;   iscc /DVersion=1.2.3 /DArch=x64 /DSource=path\to\publish SloppyBalloon.iss
; It installs for the user alone (no administrator needed), in the user's programs folder, with
; a Start menu entry. Settings and Matrix data (in %APPDATA%\SloppyBalloon) stay when it is
; removed, as they do on the other platforms; passwords stay in the Credential Manager until a
; network is removed in the app.

#ifndef Version
  #define Version "0.0.0"
#endif
#ifndef Arch
  #define Arch "x64"
#endif
#ifndef Source
  #define Source "..\SloppyBalloon\bin\publish"
#endif

[Setup]
AppId={{6A0F3C2E-5B7D-4E61-9C3A-B1A4D2E8F907}
AppName=Sloppy Balloon
AppVersion={#Version}
AppPublisher=sebastius
AppPublisherURL=https://sebastius.github.io/SloppyBalloon/
AppSupportURL=https://github.com/sebastius/SloppyBalloon/issues
DefaultDirName={autopf}\Sloppy Balloon
DefaultGroupName=Sloppy Balloon
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
OutputBaseFilename=SloppyBalloon-{#Version}-{#Arch}-setup
SetupIconFile=..\SloppyBalloon\Assets\SloppyBalloon.ico
UninstallDisplayIcon={app}\SloppyBalloon.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ShowLanguageDialog=auto
DisableWelcomePage=yes
DisableDirPage=auto
DisableReadyPage=yes
CloseApplications=yes
MinVersion=10.0.17763

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "nl"; MessagesFile: "compiler:Languages\Dutch.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Source}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Sloppy Balloon"; Filename: "{app}\SloppyBalloon.exe"
Name: "{autodesktop}\Sloppy Balloon"; Filename: "{app}\SloppyBalloon.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\SloppyBalloon.exe"; Description: "{cm:LaunchProgram,Sloppy Balloon}"; Flags: nowait postinstall skipifsilent
