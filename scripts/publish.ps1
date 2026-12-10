# 自包含单文件发布：免安装、零运行时依赖，双击即用
# 产物: dist/v<版本号或标签>/SerialTool.exe (~73MB，固定单文件名，版本通过目录与程序集版本号区分)
# 版本目录制（2026-09-19 用户要求）：每次发布新建版本目录，不覆盖历史版本；
# 同版本号重复发布自动加 _yyyyMMdd_HHmmss 后缀。发新版本 = 先升 csproj <Version>。
# 可选 -ReleaseLabel（如 "1.7.0-preview.1"）：覆盖输出目录名与程序集 InformationalVersion（支持自更新精确比对预发布与正式版）。
# 可选 -FeedbackEndpointUrl / -FeedbackAppKey（亦支持环境变量 SERIALTOOL_FEEDBACK_ENDPOINT / SERIALTOOL_FEEDBACK_APP_KEY）：注入内置免登录直传服务器地址与可选校验密钥。
# dist 根部的 SerialTool.App.exe/Config/Logs/RELEASE_NOTES.md 为版本目录制之前的遗留，本脚本不再触碰。
# 注意: WPF 不支持 PublishTrimmed（会启动失败），勿开启裁剪
param(
    [string]$ReleaseLabel = "",
    [string]$FeedbackEndpointUrl = "",
    [string]$FeedbackAppKey = ""
)

$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

$dotnet = (Get-Command dotnet -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -First 1)
if (-not $dotnet -and (Test-Path "C:\Program Files\dotnet\dotnet.exe")) { $dotnet = "C:\Program Files\dotnet\dotnet.exe" }
if (-not $dotnet) { throw "找不到 dotnet CLI" }

# 程序集内部版本号唯一来源 = csproj <Version>（APP 标题栏显示此版本号）
$csprojPath = "src/SerialTool.App/SerialTool.App.csproj"
$version = ([xml](Get-Content $csprojPath -Encoding UTF8)).Project.PropertyGroup.Version | Select-Object -First 1
if ([string]::IsNullOrWhiteSpace($version)) { throw "无法从 $csprojPath 读取 <Version>" }
$version = $version.Trim()

# 发布产物包标签：默认等于 csproj <Version>；指定 -ReleaseLabel 时（如 1.6.0-preview）用于输出目录名与程序集 InformationalVersion
$pkgLabel = if ([string]::IsNullOrWhiteSpace($ReleaseLabel)) {
    $version
} else {
    ($ReleaseLabel.Trim() -replace '^[vV]', '')
}
if ([string]::IsNullOrWhiteSpace($pkgLabel)) { throw "-ReleaseLabel 不能为空白前缀" }

$dest = "dist/v$pkgLabel"
if (Test-Path $dest) {
    $dest = "dist/v${pkgLabel}_$(Get-Date -Format yyyyMMdd_HHmmss)"
    Write-Host "dist/v$pkgLabel 已存在 → 改发布到 $dest（不覆盖历史版本）" -ForegroundColor Yellow
}

if ($pkgLabel -ne $version) {
    Write-Host "程序集内部版本: $version | 发布包标签: v$pkgLabel" -ForegroundColor Cyan
}

$resolvedEndpoint = if (-not [string]::IsNullOrWhiteSpace($FeedbackEndpointUrl)) {
    $FeedbackEndpointUrl.Trim()
} elseif (-not [string]::IsNullOrWhiteSpace($env:SERIALTOOL_FEEDBACK_ENDPOINT)) {
    $env:SERIALTOOL_FEEDBACK_ENDPOINT.Trim()
} else {
    ""
}

$resolvedAppKey = if (-not [string]::IsNullOrWhiteSpace($FeedbackAppKey)) {
    $FeedbackAppKey.Trim()
} elseif (-not [string]::IsNullOrWhiteSpace($env:SERIALTOOL_FEEDBACK_APP_KEY)) {
    $env:SERIALTOOL_FEEDBACK_APP_KEY.Trim()
} else {
    ""
}

$publishArgs = @(
    "publish", "src/SerialTool.App",
    "-c", "Release", "-r", "win-x64", "--self-contained",
    "-p:PublishSingleFile=true",
    "-p:PublishReadyToRun=true",
    "-p:EnableCompressionInSingleFile=true",
    "-p:IncludeNativeLibrariesForSelfExtract=true",
    "-p:InformationalVersion=$pkgLabel",
    "-p:IncludeSourceRevisionInInformationalVersion=false",
    "-o", $dest
)

if (-not [string]::IsNullOrWhiteSpace($resolvedEndpoint)) {
    $publishArgs += "-p:FeedbackEndpointUrl=$resolvedEndpoint"
    Write-Host "内置反馈/日志直传地址: $resolvedEndpoint" -ForegroundColor Cyan
}
if (-not [string]::IsNullOrWhiteSpace($resolvedAppKey)) {
    $publishArgs += "-p:FeedbackAppKey=$resolvedAppKey"
    Write-Host "内置反馈/日志客户端校验密钥: 已配置" -ForegroundColor Cyan
}

& $dotnet @publishArgs
if ($LASTEXITCODE -ne 0) { throw "dotnet publish 失败（exit $LASTEXITCODE）" }

# 固定单文件名（v1.7.1 起统一使用 SerialTool.exe，避免版本号后缀且兼容 GitHub Releases 资产命名；版本以目录 dist/v<版本号>/ 与程序集版本区分）
$rawExe = Join-Path $dest "SerialTool.App.exe"
$namedExe = Join-Path $dest "SerialTool.exe"
if (Test-Path $rawExe) { Move-Item $rawExe $namedExe -Force }

# 最新版本指针（脚本/人工快速定位当前版本目录）
Set-Content -Path "dist/LATEST.txt" -Value $dest -Encoding UTF8

Write-Host "`n发布完成 → $dest"
Get-ChildItem $dest | Select-Object Name, @{N = "SizeMB"; E = { [math]::Round($_.Length / 1MB, 1) } }
