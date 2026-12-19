# Build GitLite natively on Windows (MSVC toolchain) and pack the portable zip.
# Usage: powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$Dist = Join-Path $Root "dist"
$Out  = Join-Path $Dist "GitLite-Windows-x64"

Write-Host "==> cargo build --release"
Push-Location $Root
cargo build --release
Pop-Location

$Exe = Join-Path $Root "target\release\gitlite.exe"
if (-not (Test-Path $Exe)) { throw "gitlite.exe not found at $Exe" }

if (Test-Path $Out) { Remove-Item -Recurse -Force $Out }
New-Item -ItemType Directory -Force -Path $Out | Out-Null
Copy-Item $Exe (Join-Path $Out "GitLite.exe")

# Copy any Chinese usage doc from docs\ keeping its original name
Get-ChildItem (Join-Path $Root "docs") -Filter *.txt | ForEach-Object {
    Copy-Item $_.FullName (Join-Path $Out $_.Name)
}

$Zip = Join-Path $Dist "GitLite-Windows-x64.zip"
if (Test-Path $Zip) { Remove-Item -Force $Zip }
Compress-Archive -Path $Out -DestinationPath $Zip
Write-Host "Done: $Zip"
