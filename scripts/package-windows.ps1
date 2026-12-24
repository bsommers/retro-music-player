<#
.SYNOPSIS
  Build dist\retro-music-player-<version>-windows-<arch>.zip (portable: exe, LICENSE, README).
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1
.EXAMPLE
  scripts\package-windows.ps1 -Target aarch64-pc-windows-msvc
#>
[CmdletBinding()]
param(
    [string]$Target = ""
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$BinName = "retro-music-player"

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "cargo not found. Install Rust from https://rustup.rs and the MSVC C++ Build Tools."
}

$PkgId = (& cargo pkgid -p $BinName)
if ($LASTEXITCODE -ne 0) { throw "cargo pkgid failed" }
$Version = ($PkgId -split "[#@]")[-1]

$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Root "target" }

if ($Target) {
    & cargo build --release --locked -p $BinName --target $Target
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    $Exe = Join-Path $TargetDir "$Target\release\$BinName.exe"
    $Arch = $Target.Split("-")[0]
} else {
    & cargo build --release --locked -p $BinName
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    $Exe = Join-Path $TargetDir "release\$BinName.exe"
    $Arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "aarch64" } else { "x86_64" }
}
if (-not (Test-Path $Exe)) { throw "build did not produce $Exe" }

$Name = "$BinName-$Version-windows-$Arch"
$Dist = Join-Path $Root "dist"
$Stage = Join-Path $Dist $Name
$Zip = Join-Path $Dist "$Name.zip"

if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force -Path $Stage | Out-Null

Copy-Item $Exe (Join-Path $Stage "$BinName.exe")
foreach ($File in @("LICENSE", "NOTICE", "THIRD_PARTY_LICENSES.md", "README.md")) {
    $Source = Join-Path $Root $File
    if (Test-Path $Source) { Copy-Item $Source $Stage }
}

if (Test-Path $Zip) { Remove-Item -Force $Zip }
Compress-Archive -Path $Stage -DestinationPath $Zip
Remove-Item -Recurse -Force $Stage

Write-Host "built: $Zip"
