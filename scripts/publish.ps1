# Serial Tool Rust 单文件 Release 打包脚本（官方发布入口）
# 参数说明：
#   -ReleaseLabel        可选预发布/正式包标签（如 "1.9.0-rc.1"），注入编译期 SERIALTOOL_RELEASE_LABEL 并决定 dist/v<标签>/ 目录名
#   -FeedbackEndpointUrl 可选覆盖内建 Cloudflare Worker 直传地址（亦支持环境变量 SERIALTOOL_FEEDBACK_ENDPOINT 或 gitignore 的 scripts/publish.local.ps1）
#   -FeedbackAppKey      可选覆盖内建 X-SerialTool-App-Key（亦支持环境变量 SERIALTOOL_FEEDBACK_APP_KEY）
#   -Renderer            可选图形后端：glow（默认）或 wgpu
# 产物：dist/v<pkgLabel>/SerialTool.exe + dist/LATEST.txt（不覆盖已有版本目录，重打包自动追加 _yyyyMMdd_HHmmss 后缀）
param(
    [string]$ReleaseLabel = "",
    [string]$FeedbackEndpointUrl = "",
    [string]$FeedbackAppKey = "",
    [switch]$Official,
    [ValidateSet("glow", "wgpu")]
    [string]$Renderer = "glow"
)

$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

# 可选本地私有配置脚本（已在 .gitignore 中忽略）
$localOverrides = Join-Path $PSScriptRoot "publish.local.ps1"
if ($Official) {
    . "$PSScriptRoot\release-tools.ps1"
    if ($FeedbackEndpointUrl -or $FeedbackAppKey) { throw '官方打包不接受地址或密钥覆盖' }
} elseif (Test-Path $localOverrides) {
    . $localOverrides
}

$cargo = (Get-Command cargo -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -First 1)
if (-not $cargo) { throw "找不到 cargo，请先确认 Rust 工具链已加入 PATH" }

# 从根 Cargo.toml 读取唯一 Workspace 版本号
$cargoToml = Get-Content "Cargo.toml" -Raw -Encoding UTF8
$verMatch = [regex]::Match($cargoToml, '(?m)^\s*version\s*=\s*"([^"]+)"')
if (-not $verMatch.Success) { throw "无法从 Cargo.toml 读取 workspace version" }
$version = $verMatch.Groups[1].Value.Trim()

$pkgLabel = if ([string]::IsNullOrWhiteSpace($ReleaseLabel)) {
    $version
} else {
    ($ReleaseLabel.Trim() -replace '^[vV]', '')
}
if ([string]::IsNullOrWhiteSpace($pkgLabel)) { throw "-ReleaseLabel 不能为空白" }

$dest = "dist/v$pkgLabel"
if (Test-Path $dest) {
    $dest = "dist/v${pkgLabel}_$(Get-Date -Format yyyyMMdd_HHmmss)"
    Write-Host "dist/v$pkgLabel 已存在 → 改发布到 $dest（不覆盖历史版本）" -ForegroundColor Yellow
}

$resolvedEndpoint = if ($Official) {
    "" # 由 build.rs 的发布标签分支注入官方地址
} elseif (-not [string]::IsNullOrWhiteSpace($FeedbackEndpointUrl)) {
    $FeedbackEndpointUrl.Trim()
} elseif (-not [string]::IsNullOrWhiteSpace($env:SERIALTOOL_FEEDBACK_ENDPOINT)) {
    $env:SERIALTOOL_FEEDBACK_ENDPOINT.Trim()
} else {
    ""
}

$resolvedAppKey = if ($Official) {
    ""
} elseif (-not [string]::IsNullOrWhiteSpace($FeedbackAppKey)) {
    $FeedbackAppKey.Trim()
} elseif (-not [string]::IsNullOrWhiteSpace($env:SERIALTOOL_FEEDBACK_APP_KEY)) {
    $env:SERIALTOOL_FEEDBACK_APP_KEY.Trim()
} else {
    ""
}

$gitSha = ""
try {
    $gitSha = (& git rev-parse --short HEAD 2>$null).Trim()
} catch {}

$prevLabel = $env:SERIALTOOL_RELEASE_LABEL
$prevEndpoint = $env:SERIALTOOL_FEEDBACK_ENDPOINT
$prevAppKey = $env:SERIALTOOL_FEEDBACK_APP_KEY
$prevSha = $env:SERIALTOOL_GIT_SHA

try {
    $env:SERIALTOOL_RELEASE_LABEL = $pkgLabel
    $env:SERIALTOOL_FEEDBACK_ENDPOINT = $resolvedEndpoint
    $env:SERIALTOOL_FEEDBACK_APP_KEY = $resolvedAppKey
    if (-not [string]::IsNullOrWhiteSpace($gitSha)) {
        $env:SERIALTOOL_GIT_SHA = $gitSha
    }

    Write-Host "构建 Serial Tool Rust Release: v$pkgLabel (renderer=$Renderer, sha=$gitSha)" -ForegroundColor Cyan
    if (-not [string]::IsNullOrWhiteSpace($resolvedEndpoint)) {
        Write-Host "内置反馈/日志直传地址: $resolvedEndpoint" -ForegroundColor Cyan
    } else {
        Write-Host "反馈与日志直传使用默认官方服务" -ForegroundColor Cyan
    }
    if (-not [string]::IsNullOrWhiteSpace($resolvedAppKey)) {
        Write-Host "内置反馈/日志客户端校验密钥: 已配置" -ForegroundColor Cyan
    }

    $cargoArgs = @("build", "--release", "--locked", "-p", "serialtool-app")
    if ($Renderer -eq "wgpu") {
        $cargoArgs += @("--no-default-features", "--features", "wgpu-renderer")
    }

    & $cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release 失败（exit $LASTEXITCODE）" }
}
finally {
    $env:SERIALTOOL_RELEASE_LABEL = $prevLabel
    $env:SERIALTOOL_FEEDBACK_ENDPOINT = $prevEndpoint
    $env:SERIALTOOL_FEEDBACK_APP_KEY = $prevAppKey
    $env:SERIALTOOL_GIT_SHA = $prevSha
}

$builtExe = "target/release/serialtool-app.exe"
if (-not (Test-Path $builtExe)) { throw "未找到编译产物: $builtExe" }

if ($Official) { Assert-OfficialEndpoint $builtExe }
New-Item -ItemType Directory -Force -Path $dest | Out-Null
$targetExe = Join-Path $dest "SerialTool.exe"
Copy-Item $builtExe $targetExe -Force

# 写入最新目录指针（UTF-8 无 BOM）
[System.IO.File]::WriteAllText((Join-Path (Get-Location) "dist/LATEST.txt"), "$dest`r`n", [System.Text.UTF8Encoding]::new($false))

$hash = (Get-FileHash -Algorithm SHA256 $targetExe).Hash.ToLowerInvariant()
$sizeMb = [math]::Round((Get-Item $targetExe).Length / 1MB, 2)

Write-Host "`n发布完成 → $targetExe" -ForegroundColor Green
Write-Host "大小: $sizeMb MiB | SHA-256: $hash"
Get-Item $targetExe | Select-Object FullName, @{N = "SizeMiB"; E = { $sizeMb } }
