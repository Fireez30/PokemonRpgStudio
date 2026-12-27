; Inno Setup script for Pokémon RPG Studio (used by scripts\build.ps1 when Inno Setup 6 is installed).
; Values are passed on the command line: /DAppVersion=1.2.7 /DSourceDir=... /DOutputDir=... /DArch=x64

#ifndef AppVersion
  #define AppVersion "1.2.7"
#endif
#ifndef Arch
  #define Arch "x64"
#endif

[Setup]
AppId={{6F0B8A0E-5C1D-4E8B-9A57-3C2B7D1E9F41}
AppName=Pokémon RPG Studio
AppVersion={#AppVersion}
AppPublisher=Faeres
DefaultDirName={localappdata}\Programs\PokemonRpgStudio
DefaultGroupName=Pokémon RPG Studio
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir={#OutputDir}
OutputBaseFilename=PokemonRpgStudio-{#AppVersion}-win-{#Arch}-setup
SetupIconFile=app-icon.ico
UninstallDisplayIcon={app}\app-icon.ico
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
#if Arch == "x64"
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#else
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#endif

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Excludes: "install.ps1"; Flags: ignoreversion recursesubdirs createallsubdirs

; Game data: supplied default files replace their counterparts on installation;
; sprites the user added are kept. Sheets, teams, zones and settings.json are never
; touched, files absent from the package are left alone, and uninstall preserves data.
Source: "{#SourceDir}\DefaultData\*"; DestDir: "{localappdata}\PokemonRpgStudio\data"; Flags: ignoreversion recursesubdirs createallsubdirs uninsneveruninstall skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\Pokémon RPG Studio"; Filename: "{app}\PokemonRpgStudio.exe"; IconFilename: "{app}\app-icon.ico"
Name: "{autodesktop}\Pokémon RPG Studio"; Filename: "{app}\PokemonRpgStudio.exe"; IconFilename: "{app}\app-icon.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\PokemonRpgStudio.exe"; Description: "{cm:LaunchProgram,Pokémon RPG Studio}"; Flags: nowait postinstall skipifsilent
