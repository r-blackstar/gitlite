# GitLite 出包/发版前的本地门禁（零依赖：只用 cargo 与 git）
# 任何一步失败即 exit 1 —— 目的是堵住「红灯照推」和「没跑冒烟就出包」（复审 W-P2/W-P4）。
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Fail($msg) { Write-Host "[gate] 失败：$msg" -ForegroundColor Red; exit 1 }
function Ok($msg) { Write-Host "[gate] 通过：$msg" -ForegroundColor Green }

# 1) 工作区必须干净：产物必须对应可复现的源码
$dirty = git status --porcelain
if ($dirty) { Write-Host $dirty; Fail "工作区有未提交改动（产物将无法与源码对应）" }
Ok "工作区干净"

# 2) 单元测试（含被显式 ignore 的需要真实 git 的用例不在此处跑）
$testOut = cargo test --quiet 2>&1 | Out-String
if ($LASTEXITCODE -ne 0) { Write-Host $testOut; Fail "cargo test 未通过" }
$passed = ([regex]::Match($testOut, "(\d+) passed")).Groups[1].Value
$ignored = ([regex]::Match($testOut, "(\d+) ignored")).Groups[1].Value
if (-not $passed) { Write-Host $testOut; Fail "无法解析测试结果" }
Write-Host "[gate] 测试：$passed passed / $ignored ignored"
Ok "cargo test"

# 3) clippy 零警告
$clippy = cargo clippy --release --quiet -- -D warnings 2>&1 | Out-String
if ($LASTEXITCODE -ne 0) { Write-Host $clippy; Fail "clippy 有警告" }
Ok "clippy -D warnings"

# 4) 版本与 tag 必须一致（防止旧 tag 挂新产物）
$version = (Select-String -Path "Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
if (-not $version) { Fail "读不到 Cargo.toml 的 version" }
Write-Host "[gate] 版本：v$version"
$exact = git describe --exact-match --tags HEAD 2>$null
if ($exact -and $exact.Trim() -ne "v$version") {
    Fail "HEAD 上的 tag 是 $exact，但 Cargo.toml 是 v$version（版本号不一致）"
}
Ok "版本与 tag 一致（或 HEAD 未打 tag，发版时由 release.sh 校验）"

Write-Host "[gate] 全部通过，可以打包/发版" -ForegroundColor Green
exit 0
