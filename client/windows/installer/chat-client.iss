; Inno Setup Packaging Script for Chat & Video Call (Windows x64 <= 45 MB, US-030).
; Preserves %LOCALAPPDATA%\ChatVideoCall user SQLite database across upgrades/reinstalls,
; configures Windows Firewall rules for QUIC/WebRTC, and cleanly removes app binaries & rules.

#ifndef AppVersion
  #define AppVersion "0.4.0"
#endif
#ifndef StageDir
  #define StageDir "..\..\..\dist\stage\windows"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\..\dist\packages\windows"
#endif
#ifndef OutputBase
  #define OutputBase "ChatVideoCall-" + AppVersion + "-win64-setup"
#endif

[Setup]
AppId={{8D6B4F7A-9C21-4E53-A1C9-7F8D6A2E1B04}
AppName=Chat & Video Call
AppVersion={#AppVersion}
AppPublisher=Chat & Video Call Team
DefaultDirName={autopf}\ChatVideoCall
DefaultGroupName=Chat & Video Call
UninstallDisplayIcon={app}\chat_client.exe
Compression=lzma2/ultra64
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBase}
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Chat & Video Call"; Filename: "{app}\chat_client.exe"
Name: "{autodesktop}\Chat & Video Call"; Filename: "{app}\chat_client.exe"; Tasks: desktopicon

[Run]
Filename: "netsh"; Parameters: "advfirewall firewall delete rule name=""Chat & Video Call (Inbound)"""; Flags: runhidden waituntilterminated; StatusMsg: "Refreshing Windows Firewall rule..."
Filename: "netsh"; Parameters: "advfirewall firewall add rule name=""Chat & Video Call (Inbound)"" dir=in action=allow program=""{app}\chat_client.exe"" enable=yes profile=any"; Flags: runhidden waituntilterminated; StatusMsg: "Registering Windows Firewall rule..."
Filename: "{app}\chat_client.exe"; Description: "{cm:LaunchProgram,Chat & Video Call}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "netsh"; Parameters: "advfirewall firewall delete rule name=""Chat & Video Call (Inbound)"""; Flags: runhidden waituntilterminated; RunOnceId: "RemoveFirewallRule"

[UninstallDelete]
; Cleanly remove runtime shader/cache scratch files under install dir ONLY;
; NEVER delete {localappdata}\ChatVideoCall so local encrypted SQLite DB survives upgrades/reinstalls.
Type: filesandordirs; Name: "{app}\data"
