<#
.SYNOPSIS
Builds a versioned, non-overwriting Windows installer for Ecclesia Editor in `dist/`.

.DESCRIPTION
Follows the EccleSoft Labs release-archival naming convention:
    dist\EcclesiaEditor-v<yy-MM-dd>.<N>-v<version>-win-x64.exe

Every build increments the monotonic release number `<N>` (based on existing installers in
`dist/`) and refuses to overwrite an existing installer file, preserving every historical
installer side by side.

.PARAMETER Release
Optional explicit monotonic release number `<N>`. When omitted, automatically selects
`max(existing N in OutDir) + 1`, starting at 1.

.PARAMETER OutDir
Output directory for archived installers (default: `dist`).

.PARAMETER Date
Build date stamp in `yy-MM-dd` format (default: today's local date).

.PARAMETER IsccPath
Optional path to Inno Setup 6 `ISCC.exe`. Auto-detected when omitted.

.EXAMPLE
pwsh platforms/windows/build-installer.ps1
pwsh platforms/windows/build-installer.ps1 -Release 2
#>
[CmdletBinding()]
param(
    [int] $Release = 0,
    [string] $OutDir = 'dist',
    [string] $Date = (Get-Date -Format 'yy-MM-dd'),
    [string] $IsccPath = ''
)

$ErrorActionPreference = 'Stop'

$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
Push-Location $root
try {
    $versionMatch = Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^\s*version\s*=\s*"(\d+\.\d+\.\d+)"' | Select-Object -First 1
    if (-not $versionMatch) {
        throw 'Could not parse workspace version from Cargo.toml'
    }
    $version = $versionMatch.Matches[0].Groups[1].Value

    $outAbs = if ([IO.Path]::IsPathRooted($OutDir)) { $OutDir } else { Join-Path $root $OutDir }
    New-Item -ItemType Directory -Force -Path $outAbs | Out-Null

    if ($Release -le 0) {
        $maxExisting = 0
        Get-ChildItem -Path $outAbs -File -Filter 'EcclesiaEditor-v*-win*-x64.*' -ErrorAction SilentlyContinue | ForEach-Object {
            if ($_.Name -match '^EcclesiaEditor-v\d{2}-\d{2}-\d{2}\.(\d+)-v') {
                $n = [int]$Matches[1]
                if ($n -gt $maxExisting) { $maxExisting = $n }
            }
        }
        $Release = $maxExisting + 1
    }

    $outputBase = "EcclesiaEditor-v$Date.$Release-v$version-win-x64"
    $targetPath = Join-Path $outAbs "$outputBase.exe"
    if (Test-Path -LiteralPath $targetPath) {
        throw "Refusing to overwrite existing installer: $targetPath (pass a higher -Release number)"
    }

    $meta = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
    $relDir = Join-Path $meta.target_directory 'release'
    $appExe = Join-Path $relDir 'ecclesia-editor.exe'
    $cliExe = Join-Path $relDir 'ecclesia-editor-cli.exe'
    if (-not (Test-Path -LiteralPath $appExe)) {
        throw "Missing release binary: $appExe (run: cargo build --release -p ecclesia-app -p ecclesia-cli)"
    }
    if (-not (Test-Path -LiteralPath $cliExe)) {
        throw "Missing release binary: $cliExe (run: cargo build --release -p ecclesia-app -p ecclesia-cli)"
    }

    $stageDir = Join-Path $root 'platforms\windows\dist'
    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null
    Copy-Item -Force $appExe (Join-Path $stageDir 'ecclesia-editor.exe')
    Copy-Item -Force $cliExe (Join-Path $stageDir 'ecclesia-editor-cli.exe')

    if (-not $IsccPath) {
        $candidates = @(
            "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
            "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
            "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
        )
        $IsccPath = $candidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
        if (-not $IsccPath) {
            $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
            if ($cmd) { $IsccPath = $cmd.Source }
        }
        if (-not $IsccPath) {
            throw 'Inno Setup 6 (ISCC.exe) not found; install Inno Setup 6 or pass -IsccPath'
        }
    }

    $issFile = Join-Path $root 'platforms\windows\ecclesia-editor.iss'
    & $IsccPath "/DAppVersion=$version" "/DOutDir=$outAbs" "/DOutputBase=$outputBase" $issFile
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC.exe failed with exit code $LASTEXITCODE"
    }

    $item = Get-Item -LiteralPath $targetPath
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $targetPath).Hash
    Write-Output ("Installer: {0}" -f $item.FullName)
    Write-Output ("Release:   v{0}.{1} (app v{2})" -f $Date, $Release, $version)
    Write-Output ("Size:      {0:N2} MB ({1} bytes)" -f ($item.Length / 1MB), $item.Length)
    Write-Output ("SHA-256:   {0}" -f $hash)
}
finally {
    Pop-Location
}
