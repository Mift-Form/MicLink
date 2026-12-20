; MicLink installer (Inno Setup 6). Build with installer\build.ps1.
#define AppName "MicLink"
#ifndef AppVersion
  #define AppVersion "0.2.0"
#endif
#define Root ".."
#define Vendor "vendor"
#define UsbipExe "USBip-0.9.8.1-x64.exe"
#define VcDir "vendor\vc_extract\virtualcables-v2.1.0-windows-x64"

[Setup]
AppId={{6F1D0B6C-7A55-4E0B-9C0E-4D494C494E4B}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=Mift-Form
DefaultDirName={localappdata}\Programs\MicLink
DefaultGroupName=MicLink
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=output
OutputBaseFilename=MicLink-Setup-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\miclink-app.exe
CloseApplications=yes
RestartApplications=no
DisableProgramGroupPage=yes
UsedUserAreasWarning=no

[Tasks]
Name: "vcables"; Description: "Install virtual audio cables (USBip driver + Virtual Cables service): Music, Game, Browser, Voice Chat, Stream Mix, Record Mix"; GroupDescription: "Virtual audio devices:"
Name: "autostart"; Description: "Start MicLink with Windows"; GroupDescription: "Options:"; Flags: unchecked
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Options:"; Flags: unchecked

[Files]
Source: "{#Root}\target\release\miclink-app.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\target\release\miclink.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\examples\*"; DestDir: "{app}\examples"; Flags: ignoreversion
; third-party: Virtual Cables (MIT) and USBip (BSD-2-Clause) with their licenses
Source: "{#VcDir}\VirtualCables.exe"; DestDir: "{app}\VirtualCables"; Flags: ignoreversion; Tasks: vcables
Source: "{#VcDir}\LICENSE"; DestDir: "{app}\licenses\VirtualCables"; Flags: ignoreversion; Tasks: vcables
Source: "{#VcDir}\LICENSES\*"; DestDir: "{app}\licenses\VirtualCables"; Flags: ignoreversion recursesubdirs; Tasks: vcables
Source: "{#Vendor}\{#UsbipExe}"; DestDir: "{tmp}"; Flags: deleteafterinstall; Tasks: vcables

[Icons]
Name: "{group}\MicLink"; Filename: "{app}\miclink-app.exe"
Name: "{group}\Virtual Cables (manage cables)"; Filename: "{app}\VirtualCables\VirtualCables.exe"; Tasks: vcables
Name: "{group}\Uninstall MicLink"; Filename: "{uninstallexe}"
Name: "{autodesktop}\MicLink"; Filename: "{app}\miclink-app.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "MicLink"; ValueData: """{app}\miclink-app.exe"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\miclink-app.exe"; Description: "Launch MicLink"; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "{app}\VirtualCables\VirtualCables.exe"; Parameters: "--uninstall-service"; Flags: runhidden waituntilterminated skipifdoesntexist; RunOnceId: "VCUninstallService"

[Code]
const
  CablesToml =
    'listen = "127.0.0.1:3240"' + #13#10 +
    'latency_ms = 40' + #13#10 + #13#10 +
    '[[cable]]' + #13#10 + 'id = 1' + #13#10 + 'serial = "4D4C0001"' + #13#10 + 'name = "MicLink Music"' + #13#10 + #13#10 +
    '[[cable]]' + #13#10 + 'id = 2' + #13#10 + 'serial = "4D4C0002"' + #13#10 + 'name = "MicLink Game"' + #13#10 + #13#10 +
    '[[cable]]' + #13#10 + 'id = 3' + #13#10 + 'serial = "4D4C0003"' + #13#10 + 'name = "MicLink Browser"' + #13#10 + #13#10 +
    '[[cable]]' + #13#10 + 'id = 4' + #13#10 + 'serial = "4D4C0004"' + #13#10 + 'name = "MicLink Voice Chat"' + #13#10 + #13#10 +
    '[[cable]]' + #13#10 + 'id = 5' + #13#10 + 'serial = "4D4C0005"' + #13#10 + 'name = "MicLink Stream Mix"' + #13#10 + #13#10 +
    '[[cable]]' + #13#10 + 'id = 6' + #13#10 + 'serial = "4D4C0006"' + #13#10 + 'name = "MicLink Record Mix"' + #13#10;

function UsbipPath(): String;
begin
  Result := ExpandConstant('{commonpf64}\USBip\usbip.exe');
end;

procedure InstallVirtualCables();
var
  rc: Integer;
  cfgDir, cfg, defFile: String;
begin
  // 0) remember the Windows default devices: Windows makes every newly attached USB audio device the default
  defFile := ExpandConstant('{tmp}\miclink-defaults.json');
  Exec(ExpandConstant('{app}\miclink.exe'), 'default save "' + defFile + '"', '', SW_HIDE, ewWaitUntilTerminated, rc);

  // 1) restore point (USBip's own recommendation); harmless if System Protection is off
  WizardForm.StatusLabel.Caption := 'Creating a restore point...';
  Exec('powershell.exe', '-NoProfile -ExecutionPolicy Bypass -Command "try { Checkpoint-Computer -Description ''MicLink: before USBip driver'' -RestorePointType MODIFY_SETTINGS -ErrorAction Stop } catch { }"', '', SW_HIDE, ewWaitUntilTerminated, rc);

  // 2) USBip transport driver (Microsoft-signed), silent
  if not FileExists(UsbipPath()) then
  begin
    WizardForm.StatusLabel.Caption := 'Installing the USBip driver...';
    if not Exec(ExpandConstant('{tmp}\{#UsbipExe}'), '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART', '', SW_HIDE, ewWaitUntilTerminated, rc) then
      Log('USBip installer failed to start, code ' + IntToStr(rc))
    else
      Log('USBip installer exit code ' + IntToStr(rc));
  end;
  if not FileExists(UsbipPath()) then
  begin
    MsgBox('The USBip driver was not installed, so the virtual cables are not available.' + #13#10 +
           'MicLink itself is installed. You can retry later from Start > Virtual Cables > Options > Download and install driver.', mbError, MB_OK);
    Exit;
  end;

  // 3) default cables config (only if the user has none yet)
  cfgDir := ExpandConstant('{localappdata}\Virtual Cables');
  cfg := cfgDir + '\config.toml';
  if not FileExists(cfg) then
  begin
    ForceDirectories(cfgDir);
    SaveStringToFile(cfg, CablesToml, False);
  end;

  // 4) run the cables as a Windows service (starts with Windows, no admin prompt later)
  WizardForm.StatusLabel.Caption := 'Creating the virtual cables...';
  if not Exec(ExpandConstant('{app}\VirtualCables\VirtualCables.exe'), '--install-service "' + cfg + '"', '', SW_HIDE, ewWaitUntilTerminated, rc) or (rc <> 0) then
  begin
    Log('VirtualCables --install-service result ' + IntToStr(rc));
    MsgBox('The virtual cables service could not be set up automatically.' + #13#10 +
           'Open Start > Virtual Cables and use Options > Install as Windows service.', mbInformation, MB_OK);
    Exit;
  end;

  // 5) start the service now (it starts by itself at the next boot), then give the cables time to attach and
  //    put the user's default devices back
  WizardForm.StatusLabel.Caption := 'Starting the virtual cables...';
  Exec('sc.exe', 'start VirtualCables', '', SW_HIDE, ewWaitUntilTerminated, rc);
  Sleep(12000);
  Exec(ExpandConstant('{app}\miclink.exe'), 'default restore "' + defFile + '"', '', SW_HIDE, ewWaitUntilTerminated, rc);
  Sleep(6000);
  Exec(ExpandConstant('{app}\miclink.exe'), 'default restore "' + defFile + '"', '', SW_HIDE, ewWaitUntilTerminated, rc);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('vcables') then
    InstallVirtualCables();
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  rc: Integer;
  u: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    u := ExpandConstant('{commonpf64}\USBip\unins000.exe');
    // a silent uninstall (e.g. before reinstalling) must keep the shared driver
    if FileExists(u) and (not UninstallSilent) then
      if MsgBox('Also remove the USBip driver that MicLink installed for the virtual cables?' + #13#10 +
                '(Keep it if you use USBip for anything else.)', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
        Exec(u, '/VERYSILENT /NORESTART', '', SW_HIDE, ewWaitUntilTerminated, rc);
  end;
end;
