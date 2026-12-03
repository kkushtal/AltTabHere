; Built by build.ps1, which passes the version from Cargo.toml.
#define ExeName "alttabhere.exe"

[Setup]
AppId={{3F0C9B7E-61A2-4D85-B4E3-D07A1C58F962}
AppName=(Alt)TabHere
AppVersion={#AppVersion}
AppPublisher=Osman Tataroglu
AppPublisherURL=https://github.com/ozza/AltTabHere
VersionInfoVersion={#AppVersion}
SetupIconFile=..\assets\icon.ico
DefaultDirName={commonpf64}\AltTabHere
; The folder is fixed: an administrator app must live where other programs cannot replace it.
; PrepareToInstall also refuses /DIR.
DisableDirPage=yes
UsePreviousAppDir=no
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
UninstallDisplayIcon={app}\{#ExeName}
OutputDir=..\target\installer
OutputBaseFilename=AltTabHere-Setup-{#AppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "tr"; MessagesFile: "compiler:Languages\Turkish.isl"

[CustomMessages]
en.AutostartFailed=(Alt)TabHere was installed, but it could not be set to start with Windows.
tr.AutostartFailed=(Alt)TabHere kuruldu, ancak Windows ile başlatma ayarlanamadı.
en.WrongFolder=The installation folder cannot be changed.
tr.WrongFolder=Kurulum klasörü değiştirilemez.
en.Autostart=Start with Windows
tr.Autostart=Windows ile başlat
en.CloseFailed=The running copy could not be closed. Exit it from its notification area icon and try again.
tr.CloseFailed=Çalışan kopya kapatılamadı. Bildirim alanındaki simgesinden çıkıp yeniden deneyin.

[Tasks]
Name: "autostart"; Description: "{cm:Autostart}"; Check: IsFirstInstall

[Files]
Source: "..\target\release\{#ExeName}"; DestDir: "{app}"; Flags: ignoreversion uninsrestartdelete
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\(Alt)TabHere"; Filename: "{app}\{#ExeName}"

[Run]
Filename: "{app}\{#ExeName}"; Description: "{cm:LaunchProgram,(Alt)TabHere}"; Flags: postinstall nowait runascurrentuser

[UninstallRun]
Filename: "{app}\{#ExeName}"; Parameters: "--uninstall"; RunOnceId: "Cleanup"

[Code]
function InstallFolder: String;
begin
  Result := ExpandConstant('{commonpf64}\AltTabHere');
end;

{ Later installs keep the choice made in the app's menu. }
function IsFirstInstall: Boolean;
begin
  Result := not FileExists(InstallFolder + '\{#ExeName}');
end;

{ False while a copy runs, also in another user's session. }
function CanReplace(Exe: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := True;
  try
    Stream := TFileStream.Create(Exe, fmOpenReadWrite or fmShareDenyNone);
    Stream.Free;
  except
    Result := False;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Exe: String;
  ExitCode: Integer;
begin
  Result := '';
  if CompareText(ExpandConstant('{app}'), InstallFolder) <> 0 then
  begin
    Result := CustomMessage('WrongFolder');
    Exit;
  end;
  Exe := ExpandConstant('{app}\{#ExeName}');
  if FileExists(Exe) then
    if not Exec(Exe, '--quit', '', SW_HIDE, ewWaitUntilTerminated, ExitCode) or (ExitCode <> 0) or not CanReplace(Exe) then
      Result := CustomMessage('CloseFailed');
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  ExitCode: Integer;
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('autostart') then
    if not Exec(ExpandConstant('{app}\{#ExeName}'), '--enable-autostart', '', SW_HIDE, ewWaitUntilTerminated, ExitCode) or (ExitCode <> 0) then
      SuppressibleMsgBox(CustomMessage('AutostartFailed'), mbError, MB_OK, IDOK);
end;
