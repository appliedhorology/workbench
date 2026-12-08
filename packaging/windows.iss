[Setup]
AppId=com.appliedhorology.WorkbenchBuilds
AppName=Workbench
AppVersion={#Version}
AppPublisher=Applied Horology
AppPublisherURL=https://appliedhorology.com
DefaultDirName={autopf}\Workbench
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\assets\workbench.ico
UninstallDisplayIcon={app}\bin\ah-workbench.exe
OutputDir=..\target\packages
OutputBaseFilename=Workbench-{#Version}-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\target\windows\*"; DestDir: "{app}"; Flags: recursesubdirs ignoreversion

[Icons]
Name: "{autoprograms}\Workbench"; Filename: "{app}\bin\ah-workbench.exe"
Name: "{autodesktop}\Workbench"; Filename: "{app}\bin\ah-workbench.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\bin\ah-workbench.exe"; Description: "{cm:LaunchProgram,Workbench}"; Flags: nowait postinstall skipifsilent
