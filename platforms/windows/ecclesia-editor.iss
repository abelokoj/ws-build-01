; Ecclesia Editor: Inno Setup 6 Windows Installer Script
; Preferred build entrypoint (auto-increments release number & never overwrites previous installers):
;   pwsh platforms\windows\build-installer.ps1

#define AppName "Ecclesia Editor"
#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef OutDir
  #define OutDir "..\..\dist"
#endif
#ifndef OutputBase
  #define OutputBase "EcclesiaEditor-v00-00-00.0-v" + AppVersion + "-win-x64"
#endif
#define AppPublisher "Ecclesia Editor Contributors"
#define AppURL "https://ecclesia.dev"
#define AppExeName "ecclesia-editor.exe"
#define CliExeName "ecclesia-editor-cli.exe"

[Setup]
AppId={{5B7A149E-9A41-4C5E-8B2F-71E04C8D9A20}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/docs
AppUpdatesURL={#AppURL}/releases
DefaultDirName={autopf}\Ecclesia Editor
DefaultGroupName={#AppName}
AllowNoIcons=yes
; LicenseFile=..\..\LICENSE  ; Intentionally omitted until project license is finalized
OutputDir={#OutDir}
OutputBaseFilename={#OutputBase}
SetupIconFile=Assets\ecclesia.ico
UninstallDisplayIcon={app}\{#AppExeName}
ArchitecturesAllowed=x64compatible arm64
ArchitecturesInstallIn64BitMode=x64compatible arm64
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ChangesEnvironment=yes
ChangesAssociations=yes
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
MinVersion=10.0.19041
CloseApplications=force

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "Add `ecclesia-editor-cli` CLI to PATH (requires shell restart)"; GroupDescription: "System Integration:"
Name: "addcontextmenufiles"; Description: "Add ""Open with Ecclesia"" action to Windows Explorer file context menu"; GroupDescription: "System Integration:"
Name: "addcontextmenufolders"; Description: "Add ""Open with Ecclesia"" action to Windows Explorer directory context menu"; GroupDescription: "System Integration:"
Name: "associatefiles"; Description: "Register Ecclesia Editor as a handler for supported text, code, and Typst files"; GroupDescription: "System Integration:"; Flags: unchecked

[Files]
Source: "dist\ecclesia-editor.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "dist\ecclesia-editor-cli.exe"; DestDir: "{app}\bin"; DestName: "{#CliExeName}"; Flags: ignoreversion
Source: "Assets\ecclesia.ico"; DestDir: "{app}"; Flags: ignoreversion
Source: "Assets\fonts\MapleMono-NF-Regular.ttf"; DestDir: "{app}\fonts"; Flags: ignoreversion
Source: "Assets\fonts\MapleMono-NF-Bold.ttf"; DestDir: "{app}\fonts"; Flags: ignoreversion
Source: "Assets\fonts\MapleMono-NF-Italic.ttf"; DestDir: "{app}\fonts"; Flags: ignoreversion
Source: "Assets\fonts\MapleMono-NF-BoldItalic.ttf"; DestDir: "{app}\fonts"; Flags: ignoreversion
Source: "Assets\fonts\MapleMono-OFL.txt"; DestDir: "{app}\fonts"; Flags: ignoreversion
Source: "Assets\fonts\FiraMath-Regular.otf"; DestDir: "{app}\fonts"; Flags: ignoreversion
Source: "Assets\fonts\FiraMath-OFL.txt"; DestDir: "{app}\fonts"; Flags: ignoreversion
Source: "dist\EcclesiaShellExt.dll"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"; IconFilename: "{app}\{#AppExeName}"
Name: "{group}\{cm:UninstallProgram,{#AppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; IconFilename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Registry]
; App Paths registration
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#AppExeName}"; ValueType: string; ValueName: ""; ValueData: "{app}\{#AppExeName}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#AppExeName}"; ValueType: string; ValueName: "Path"; ValueData: "{app}"

; Explorer file context menu
Root: HKA; Subkey: "Software\Classes\*\shell\OpenWithEcclesia"; ValueType: string; ValueName: ""; ValueData: "Open with Ecclesia"; Tasks: addcontextmenufiles; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\*\shell\OpenWithEcclesia"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#AppExeName}"; Tasks: addcontextmenufiles
Root: HKA; Subkey: "Software\Classes\*\shell\OpenWithEcclesia\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExeName}"" ""%1"""; Tasks: addcontextmenufiles

; Explorer folder & background context menu
Root: HKA; Subkey: "Software\Classes\Directory\shell\OpenWithEcclesia"; ValueType: string; ValueName: ""; ValueData: "Open with Ecclesia"; Tasks: addcontextmenufolders; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Directory\shell\OpenWithEcclesia"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#AppExeName}"; Tasks: addcontextmenufolders
Root: HKA; Subkey: "Software\Classes\Directory\shell\OpenWithEcclesia\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExeName}"" ""%V"""; Tasks: addcontextmenufolders

Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\OpenWithEcclesia"; ValueType: string; ValueName: ""; ValueData: "Open with Ecclesia"; Tasks: addcontextmenufolders; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\OpenWithEcclesia"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#AppExeName}"; Tasks: addcontextmenufolders
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\OpenWithEcclesia\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExeName}"" ""%V"""; Tasks: addcontextmenufolders

; Optional file associations
Root: HKA; Subkey: "Software\Classes\Ecclesia.Document"; ValueType: string; ValueName: ""; ValueData: "Ecclesia Source Document"; Tasks: associatefiles; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Ecclesia.Document\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#AppExeName}"; Tasks: associatefiles
Root: HKA; Subkey: "Software\Classes\Ecclesia.Document\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExeName}"" ""%1"""; Tasks: associatefiles
Root: HKA; Subkey: "Software\Classes\.typ\OpenWithProgids"; ValueType: string; ValueName: "Ecclesia.Document"; ValueData: ""; Tasks: associatefiles; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.md\OpenWithProgids"; ValueType: string; ValueName: "Ecclesia.Document"; ValueData: ""; Tasks: associatefiles; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.rs\OpenWithProgids"; ValueType: string; ValueName: "Ecclesia.Document"; ValueData: ""; Tasks: associatefiles; Flags: uninsdeletevalue

; Append `{app}\bin` to user PATH when selected (guarding against empty PATH)
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{code:GetPathWithAppBin}"; Tasks: addtopath; Check: NeedsAddPath(ExpandConstant('{app}\bin'))

[Code]
function NormalizePathEntry(const PathEntry: string): string;
begin
  Result := Trim(PathEntry);
  while (Length(Result) > 1) and (Result[Length(Result)] = '\') do
    Delete(Result, Length(Result), 1);
end;

function NeedsAddPath(Param: string): boolean;
var
  OrigPath: string;
  Target: string;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
  begin
    Result := True;
    exit;
  end;
  if Trim(OrigPath) = '' then
  begin
    Result := True;
    exit;
  end;
  Target := Uppercase(NormalizePathEntry(Param));
  Result := Pos(';' + Target + ';', ';' + Uppercase(OrigPath) + ';') = 0;
end;

function GetPathWithAppBin(Param: string): string;
var
  OrigPath: string;
  BinDir: string;
begin
  BinDir := ExpandConstant('{app}\bin');
  if (not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath)) or (Trim(OrigPath) = '') then
  begin
    Result := BinDir;
  end
  else if OrigPath[Length(OrigPath)] = ';' then
  begin
    Result := OrigPath + BinDir;
  end
  else
  begin
    Result := OrigPath + ';' + BinDir;
  end;
end;

procedure RemoveDirFromUserPath(const DirToRemove: string);
var
  OrigPath, NewPath, Entry, Target: string;
  SepPos: Integer;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
    exit;

  Target := Uppercase(NormalizePathEntry(DirToRemove));
  NewPath := '';

  while Length(OrigPath) > 0 do
  begin
    SepPos := Pos(';', OrigPath);
    if SepPos > 0 then
    begin
      Entry := Copy(OrigPath, 1, SepPos - 1);
      Delete(OrigPath, 1, SepPos);
    end
    else
    begin
      Entry := OrigPath;
      OrigPath := '';
    end;

    if (Trim(Entry) <> '') and (Uppercase(NormalizePathEntry(Entry)) <> Target) then
    begin
      if NewPath <> '' then
        NewPath := NewPath + ';';
      NewPath := NewPath + Entry;
    end;
  end;

  RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', NewPath);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
  begin
    RemoveDirFromUserPath(ExpandConstant('{app}\bin'));
  end;
end;

[Run]
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(AppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
