# Fetch official PortableGit (latest 64-bit) and extract it into .\git
# The app only uses this bundled git; it never falls back to a system git.
# Usage: powershell -ExecutionPolicy Bypass -File scripts\fetch-portable-git.ps1
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$GitDir = Join-Path $Root "git"

if (Test-Path (Join-Path $GitDir "cmd\git.exe")) {
    Write-Host "portable git already present: $GitDir"
    exit 0
}

$rel = Invoke-RestMethod -Uri "https://api.github.com/repos/git-for-windows/git/releases/latest" -Headers @{ "User-Agent" = "gitlite-build" }
$asset = $rel.assets | Where-Object { $_.name -like "PortableGit-*-64-bit.7z.exe" } | Select-Object -First 1
if (-not $asset) { throw "PortableGit asset not found in latest release" }
$name = $asset.name

# Prefer a China mirror (fast), fall back to GitHub directly
$mirrors = @(
    "https://mirror.nju.edu.cn/github-release/git-for-windows/git/LatestRelease/$name",
    "https://mirrors.tuna.tsinghua.edu.cn/github-release/git-for-windows/git/LatestRelease/$name"
)
$tmp = Join-Path $env:TEMP $name
$got = $false
foreach ($m in $mirrors) {
    try {
        Write-Host "==> downloading $m"
        Invoke-WebRequest -Uri $m -OutFile $tmp -UseBasicParsing
        $got = $true
        break
    } catch {
        Write-Host "mirror failed, trying next"
    }
}
if (-not $got) {
    Write-Host "==> downloading $($asset.browser_download_url)"
    Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $tmp -UseBasicParsing
}

if (Test-Path $GitDir) { Remove-Item -Recurse -Force $GitDir }
New-Item -ItemType Directory -Force -Path $GitDir | Out-Null
Write-Host "==> extracting to $GitDir"
& $tmp -o"$GitDir" -y | Out-Null
Remove-Item $tmp -Force

if (-not (Test-Path (Join-Path $GitDir "cmd\git.exe"))) { throw "extract failed: cmd\git.exe missing" }
Write-Host "done: $(Join-Path $GitDir 'cmd\git.exe')"
