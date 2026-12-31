; Run by ../release.ps1, which passes Version, Files (the published app), Arch (x64 or arm64) and Out.

#define Exe "PiPup-desktop.exe"
#define Rule "PiPup-desktop"

[Setup]
AppId={{6E0B6B8C-5B1E-4C0B-9C3A-0F1B7F6D2A51}
AppName=PiPup-desktop
AppVersion={#Version}
AppPublisher=Red Dirt Solutions
AppPublisherURL=https://github.com/RedDirtSolutions/PiPup-desktop
VersionInfoVersion={#Version}
; for all users, because Windows Firewall only takes rules from an administrator
PrivilegesRequired=admin
DefaultDirName={autopf}\PiPup-desktop
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
; Windows 11
MinVersion=10.0.22000
OutputDir={#Out}
OutputBaseFilename=PiPup-desktop-{#Version}-windows-{#Arch}
SetupIconFile=..\App\Assets\PiPup-desktop.ico
UninstallDisplayIcon={app}\{#Exe}
UninstallDisplayName=PiPup-desktop
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
CloseApplications=force
RestartApplications=no
; the entry for opening at sign-in belongs to the person who installs
UsedUserAreasWarning=no

[Files]
Source: "{#Files}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[InstallDelete]
; parts an older version had and this one does not
Type: files; Name: "{app}\*.dll"
Type: files; Name: "{app}\*.pri"

[Icons]
Name: "{autoprograms}\PiPup-desktop"; Filename: "{app}\{#Exe}"

[Registry]
; the app itself writes this when asked to; it goes when the app goes
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "PiPup-desktop"; Flags: uninsdeletevalue dontcreatekey

[Run]
; Home Assistant has to reach this PC. Networks marked as public stay closed.
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""{#Rule}"""; Flags: runhidden
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""{#Rule}"" description=""Lets Home Assistant send popups to this PC"" dir=in action=allow program=""{app}\{#Exe}"" protocol=TCP profile=private,domain"; StatusMsg: "Allowing Home Assistant through Windows Firewall..."; Flags: runhidden
Filename: "{app}\{#Exe}"; Description: "Open PiPup-desktop"; Flags: nowait postinstall skipifsilent runasoriginaluser

[UninstallRun]
Filename: "{app}\{#Exe}"; Parameters: "--quit"; RunOnceId: "Quit"; Flags: runhidden
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""{#Rule}"""; RunOnceId: "Firewall"; Flags: runhidden

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  { a copy that is running says goodbye to Home Assistant and closes }
  if FileExists(ExpandConstant('{app}\{#Exe}')) then
    Exec(ExpandConstant('{app}\{#Exe}'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Result := '';
end;
