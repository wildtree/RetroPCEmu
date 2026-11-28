# Builds emu.exe and the Inno Setup 7 installer into dist\.
#   pwsh packaging\windows\build.ps1 [-Iscc <path to ISCC.exe>] [-NoBuild]
param(
    [string]$Iscc = "",
    [switch]$NoBuild
)
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot\..\.."

$m = Select-String -Path "$root\Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $m) { throw "version not found in Cargo.toml" }
$version = $m.Matches[0].Groups[1].Value

if (-not $NoBuild) {
    Push-Location $root
    try {
        cargo build --release -p emu-desktop
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    } finally { Pop-Location }
}

if (-not $Iscc) {
    $cands = @(
        "$env:LOCALAPPDATA\Programs\Inno Setup 7\ISCC.exe",
        "${env:ProgramFiles}\Inno Setup 7\ISCC.exe",
        "${env:ProgramFiles(x86)}\Inno Setup 7\ISCC.exe"
    )
    $Iscc = $cands | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $Iscc) {
        $c = Get-Command ISCC.exe -ErrorAction SilentlyContinue
        if ($c) { $Iscc = $c.Source }
    }
    if (-not $Iscc) { throw "ISCC.exe (Inno Setup 7) not found; pass -Iscc" }
}

New-Item -ItemType Directory -Force "$root\dist" | Out-Null
& $Iscc "/DAppVersion=$version" "$PSScriptRoot\emu.iss"
if ($LASTEXITCODE -ne 0) { throw "ISCC failed" }
Get-Item "$root\dist\emu-$version-windows-x64-setup.exe"
