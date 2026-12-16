[Setup]
AppId={{6F1C2C0A-9A55-4D0B-8B0E-2C7A4E1D9B31}
AppName=SC Client
AppVersion=0.4.0
AppPublisher=hugeneq
AppPublisherURL=https://github.com/hugeneq/scc-client
DefaultDirName={autopf}\SC Client
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=.
OutputBaseFilename=SC-Client-Setup
Compression=lzma2/ultra
SolidCompression=yes
WizardStyle=modern
DisableWelcomePage=no
SetupIconFile=assets\icon.ico
WizardImageFile=assets\wizard-164.bmp,assets\wizard-192.bmp,assets\wizard-246.bmp,assets\wizard-273.bmp,assets\wizard-328.bmp
WizardSmallImageFile=assets\small-55.bmp,assets\small-64.bmp,assets\small-83.bmp,assets\small-92.bmp,assets\small-110.bmp
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\sc-client.exe

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Messages]
WelcomeLabel1=Добро пожаловать в SC Client
WelcomeLabel2=Лёгкий плеер для SoundCloud: вставь ссылку на трек или плейлист, и музыка заиграет.%n%nУстановка займёт несколько секунд и не требует прав администратора.
FinishedHeadingLabel=Всё готово
FinishedLabel=SC Client установлен. Запусти его и вставь первую ссылку.
FinishedLabelNoIcons=SC Client установлен. Запусти его и вставь первую ссылку.

[Tasks]
Name: "desktopicon"; Description: "Ярлык на рабочем столе"

[Files]
Source: "target\release\sc-client.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\SC Client"; Filename: "{app}\sc-client.exe"
Name: "{autodesktop}\SC Client"; Filename: "{app}\sc-client.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\sc-client.exe"; Description: "Запустить SC Client"; Flags: nowait postinstall skipifsilent
