[Setup]
AppId={{6F1C2C0A-9A55-4D0B-8B0E-2C7A4E1D9B31}
AppName=SC Client
AppVersion=0.2.0
DefaultDirName={autopf}\SC Client
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=.
OutputBaseFilename=SC-Client-Setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\sc-client.exe

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "desktopicon"; Description: "Ярлык на рабочем столе"

[Files]
Source: "target\release\sc-client.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\SC Client"; Filename: "{app}\sc-client.exe"
Name: "{autodesktop}\SC Client"; Filename: "{app}\sc-client.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\sc-client.exe"; Description: "Запустить SC Client"; Flags: nowait postinstall skipifsilent
