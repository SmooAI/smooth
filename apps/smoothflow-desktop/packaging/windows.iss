; The Windows installer, for one person and without administrator rights.
; Built by packaging/package.sh with
;   ISCC /DVersion=… /DFiles=<folder with the programs> /O<out> windows.iss
;
; Every version gets a folder of its own (src/install.rs): the terminals of
; running sessions keep the old programs open. The app deletes old versions
; once nothing runs from them.
;
; /START=1 starts the app afterwards; an update passes it (src/updates.rs).

#define Name "SmoothFlow"
#define Exe "smoothflow.exe"

[Setup]
AppId={{6E0B7E0B-9F0B-4B0E-8E3E-5B7C8A4C2F61}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name} {#Version}
AppPublisher=Smoo AI
AppPublisherURL=https://smoo.ai
VersionInfoVersion={#Version}
OutputBaseFilename=SmoothFlow-{#Version}-windows-x86_64
DefaultDirName={localappdata}\Programs\SmoothFlow
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
SetupIconFile=icon.ico
UninstallDisplayIcon={app}\versions\{#Version}\{#Exe}
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
; Nothing that runs is replaced, so nothing must be closed.
CloseApplications=no
RestartApplications=no

[Files]
Source: "{#Files}\*"; DestDir: "{app}\versions\{#Version}"; Flags: recursesubdirs ignoreversion

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\versions\{#Version}\{#Exe}"; WorkingDir: "{userdocs}"; AppUserModelID: "ai.smoo.smoothflow"

[Run]
Filename: "{app}\versions\{#Version}\{#Exe}"; Description: "Start {#Name}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\versions\{#Version}\{#Exe}"; Flags: nowait; Check: IsUpdate

[UninstallDelete]
; What the app put there itself. Projects and sessions are in ~/.smooth and stay.
Type: filesandordirs; Name: "{app}\versions"
Type: filesandordirs; Name: "{app}\downloads"
Type: dirifempty; Name: "{app}"

[Code]
function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:START|0}') = '1';
end;
