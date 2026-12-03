# Builds the release exe and the installer. Pass -Iscc if Inno Setup 6 is elsewhere.
param([string]$Iscc)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
if (-not $Iscc) {
    $Iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" |
        Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $Iscc) { throw 'Inno Setup 6 was not found.' }
}
$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "(.+)"').Groups[1].Value

# Keeps the builder's user folder out of the published exe. RUSTFLAGS would replace
# .cargo/config.toml, so the flag is added through --config instead.
$config = Join-Path $env:TEMP 'alttabhere-build.toml'
@"
[target.x86_64-pc-windows-msvc]
rustflags = ['--remap-path-prefix=$env:USERPROFILE=~']
"@ | Set-Content $config -Encoding ascii
cargo build --release --config $config
if ($LASTEXITCODE) { throw 'cargo build failed' }
Remove-Item $config

& $Iscc /Q "/DAppVersion=$version" installer\setup.iss
if ($LASTEXITCODE) { throw 'ISCC failed' }
Get-Item "target\installer\AltTabHere-Setup-$version.exe"
