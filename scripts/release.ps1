#Requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('Preview','Stable')][string]$Channel,
    [string]$Version,
    [string]$Title,
    [switch]$StagedOnly,
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
$utf8 = [Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding = $utf8
$OutputEncoding = $utf8
$root = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $root
. "$PSScriptRoot\release-tools.ps1"
$repo = 'murakami-yu/Serial_Tool'
$preview = $Channel -eq 'Preview'
$kind = if ($preview) { '预览版' } else { '正式版' }
$mutex = [Threading.Mutex]::new($false,'Local\SerialTool-Release')
try { $owned = $mutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $owned = $true }
if (!$owned) { throw '已有发布任务正在运行' }
try {
    Invoke-Checked git -c core.quotepath=false status -sb
    Invoke-Checked git log -n 5 --oneline
    $localTags = @(Invoke-Checked git tag --sort=-v:refname)
    $manifest = [IO.File]::ReadAllText("$root\Cargo.toml")
    if ($manifest -notmatch '(?m)^\[workspace\.package\]\s+version\s*=\s*"(\d+\.\d+\.\d+)"') { throw '工作区版本读取失败' }
    $workspace = $Matches[1]
    if ((Invoke-Checked git branch --show-current) -ne 'main') { throw '请在 main 分支发布' }
    $origin = Invoke-Checked git remote get-url --push origin
    if ($origin -notmatch ('^(https://github\.com/|git@github\.com:)' + $repo + '(\.git)?$')) { throw 'origin 与目标 GitHub 仓库不一致' }
    $remote = @(Invoke-Checked git ls-remote --refs origin refs/heads/main 'refs/tags/v*')
    $remoteHead = (($remote -match '\srefs/heads/main$')[0] -split '\s+')[0]
    $tags = @($remote -match '\srefs/tags/' -replace '^.*refs/tags/', '')
    $head = Invoke-Checked git rev-parse HEAD
    Invoke-Checked git merge-base --is-ancestor $remoteHead $head
    $stableTag = Invoke-Checked gh api "repos/$repo/releases/latest" --jq .tag_name
    $stable = [version]$stableTag.TrimStart('v')
    $pending = "$root\target\release-$Channel.pending.json"
    $other = if ($preview) { 'Stable' } else { 'Preview' }
    if (!$DryRun -and (Test-Path -LiteralPath "$root\target\release-$other.pending.json")) { throw "请先完成 $other 渠道的上一次发布" }
    $state = $null
    if (Test-Path -LiteralPath $pending) {
        $state = [IO.File]::ReadAllText($pending) | ConvertFrom-Json
        if ($state.head -ne $head -or (git status --porcelain) -or
            $state.tag -notmatch '^v\d+\.\d+\.\d+(-preview\.\d+)?$' -or
            $preview -ne ($state.tag -match '-preview\.')) { throw "待续发布与当前源码不符，请核对 $pending" }
        $tag = $state.tag
        $label = $tag.Substring(1)
        $Title = $state.title
        Write-Host "继续上次发布 $tag" -ForegroundColor Yellow
    } else {
        $label = Get-ReleaseLabel $Channel $workspace $stable ($tags + $localTags) $Version
        $tag = "v$label"
        if ($tags -contains $tag -or $localTags -contains $tag) { throw "$tag 已存在" }
        $baseVersion = [version]($label.Split('-')[0])
        if (!$Version -and ($baseVersion.Minor -ne $stable.Minor -or $baseVersion.Major -ne $stable.Major)) {
            throw '跨主版本或次版本发布时请用 -Version 明确指定目标版本'
        }
        if ((Test-Path -LiteralPath "$root\dist\$tag") -and !$DryRun) { throw "已有同名产物 dist\$tag，请先检查" }
        $atHead = @(Invoke-Checked git tag --points-at HEAD)
        if (!$DryRun -and !(git status --porcelain) -and ($atHead -contains $stableTag -or ($preview -and ($atHead -match '-preview\.')))) {
            throw '当前提交已经发布，未发现新改动'
        }
    }
    $since = $stableTag
    if ($preview) {
        $last = $localTags | Where-Object { $_ -match '-preview\.\d+$' -and $tags -contains $_ } | Select-Object -First 1
        if ($last -and [version]($last.Substring(1).Split('-')[0]) -gt $stable) { $since = $last }
    }
    $notesFile = "$root\target\release-notes-$tag.md"
    $notes = if ($state -and !(Test-Path -LiteralPath $notesFile)) { $state.notes } else { Get-ReleaseNotes $notesFile $since $preview }
    if (!$Title) { $Title = (($notes -split "`n")[0].Substring(2) -split '[。，]',2)[0].Trim() }
    if ($Title -match '[\r\n]' -or $Title.Length -gt 80) { throw '发布标题须为 80 字以内的一行文字' }
    $displayName = "Serial Tool $tag — $Title"
    $binary = "$root\dist\$tag\SerialTool.exe"
    $extra = @(Invoke-Checked git -c core.quotepath=false ls-files --others --exclude-standard)
    if ($StagedOnly -and (!$preview -or $extra -or (Invoke-Checked git diff --name-only))) {
        throw '仅暂存区模式限预览版。请先核对清单，确保没有未暂存的源码改动。'
    }
    $unknown = @($extra -notmatch '^(发布(预览|正式)版\.cmd|(crates|tools)/.+\.(rs|toml)|Docs/.+\.md|scripts/(release|release-tools|test-release)\.ps1)$')
    if ($unknown) { throw "发现未纳入发布范围的新文件，请检查后再发布：$unknown" }
    Write-Host "当前工作区 $workspace · 正式版 $stableTag · 本次$kind $tag" -ForegroundColor Cyan
    Write-Host $displayName
    Write-Host $notes
    if ($preview) { Write-Host 'GitHub Pre-release，保持正式版与官方镜像不变' }
    else { Write-Host 'GitHub Latest，部署并核验官方镜像和清单' }
    if ($DryRun) { Write-Host '演练结束，未改动文件或远端。'; return }

    & "$PSScriptRoot\test-release.ps1"
    $env:GIT_TERMINAL_PROMPT = '0'
    $env:GH_PROMPT_DISABLED = '1'
    Get-Command cargo,curl.exe -ErrorAction Stop | Out-Null
    if (!$preview) { Get-Command ssh.exe -ErrorAction Stop | Out-Null }

    foreach ($process in Get-Process -Name SerialTool,serialtool-app -ErrorAction SilentlyContinue) {
        Write-Host "正在正常关闭旧版 $($process.ProcessName)"
        if (!$process.CloseMainWindow() -or !$process.WaitForExit(15000)) { throw '旧版仍在运行，未强制终止' }
    }
    # Official builds never inherit private packaging settings. Tests provide their own loopback URLs.
    $env:SERIALTOOL_FEEDBACK_ENDPOINT = $null
    $env:SERIALTOOL_FEEDBACK_APP_KEY = $null
    $env:SERIALTOOL_RELEASE_LABEL = $label
    $env:SERIALTOOL_GIT_SHA = Invoke-Checked git rev-parse --short HEAD
    $gitIdentity = @()
    if (!(git config --get user.email) -or !(git config --get user.name)) {
        $user = (Invoke-Checked gh api user --jq '{login,id}') -join '' | ConvertFrom-Json
        $gitIdentity = @('-c',"user.name=$($user.login)",'-c',"user.email=$($user.id)+$($user.login)@users.noreply.github.com")
    }
    if (!$state) {
        Set-ReleaseFiles $tag $preview $workspace
        New-Item -ItemType Directory -Force -Path "$root\target" | Out-Null
        [IO.File]::WriteAllText($notesFile, $notes, $utf8)
        if ($StagedOnly) {
            # Preview metadata only. All source changes have already been reviewed and staged.
            Invoke-Checked git add '--' README.md
        } else {
            Invoke-Checked git add --update '--' .
            if ($extra) { Invoke-Checked git add '--' @extra }
        }
        Invoke-Checked git diff --cached --check
        $tree = Invoke-Checked git write-tree
        Invoke-CargoGate build --workspace --locked
        Invoke-CargoGate build --workspace --release --locked
        Invoke-CargoGate test --workspace --locked
        if ([IO.Ports.SerialPort]::GetPortNames() -contains 'COM4' -and
            (Get-CimInstance Win32_PnPEntity -Filter "Name LIKE '%CH340% (COM4)'")) {
            Invoke-CargoGate test --locked -p serialtool-app -p serialtool-backends '--' hardware_ --ignored --nocapture
        }
        Test-ReleaseApp "$root\target\release\serialtool-app.exe" $label $env:SERIALTOOL_GIT_SHA '--qa-screenshots'
        if ((Invoke-Checked git rev-parse HEAD) -ne $head -or (Invoke-Checked git write-tree) -ne $tree -or
            (Invoke-Checked git diff --name-only) -or (Invoke-Checked git ls-files --others --exclude-standard)) { throw '验证期间源码已变化，停止发布' }
        Invoke-Checked git @gitIdentity commit -m "发布 $tag $kind，$Title" -m $notes.Trim()
        $head = Invoke-Checked git rev-parse HEAD
        $state = [pscustomobject]@{ tag=$tag; head=$head; title=$Title; stable=$stableTag; digest=''; notes=$notes }
        [IO.File]::WriteAllText($pending, ($state | ConvertTo-Json), $utf8)
    }
    if ($notes -cne $state.notes) { throw '待续发布的更新说明已变化' }
    [IO.File]::WriteAllText($notesFile, $notes, $utf8)
    if ($state.stable -ne $stableTag -and $tag -ne $stableTag) { throw '远端正式版本已变化，请先检查' }
    $short = Invoke-Checked git rev-parse --short HEAD
    $env:SERIALTOOL_GIT_SHA = $short
    if ($head -ne $remoteHead) { Invoke-Checked git push origin main }
    if (!$state.digest) {
        if (Test-Path -LiteralPath "$root\dist\$tag") { throw "待核对已有目录 dist\$tag" }
        & "$PSScriptRoot\publish.ps1" -ReleaseLabel $label -Official
        $state.digest = (Get-FileHash -LiteralPath $binary -Algorithm SHA256).Hash.ToLowerInvariant()
        [IO.File]::WriteAllText($pending, ($state | ConvertTo-Json), $utf8)
    }
    $digest = $state.digest
    if ($digest -ne (Get-FileHash -LiteralPath $binary -Algorithm SHA256).Hash) { throw '文件与待发布产物不一致' }
    Test-ReleaseApp $binary $label $short '--qa-m3-screenshots'
    if ((Invoke-Checked git rev-parse HEAD) -ne $head -or (git status --porcelain) -or
        ((Invoke-Checked git ls-remote --refs origin refs/heads/main) -split '\s+')[0] -ne $head) { throw '本地或远端源码已变化' }

    if ($localTags -notcontains $tag) { Invoke-Checked git @gitIdentity tag -a $tag -m "$($displayName)（$kind）" $head }
    if ((Invoke-Checked git rev-parse "$tag^{commit}") -ne $head) { throw "$tag 指向其他提交" }
    Invoke-Checked git push origin "refs/tags/$tag"
    $published = @(Invoke-Checked gh release list --repo $repo --limit 100 --json tagName --jq '.[].tagName')
    if ($published -notcontains $tag) {
        $flags = @(if ($preview) { '--prerelease','--latest=false' } else { '--latest' })
        Invoke-Checked gh release create $tag "$binary#SerialTool.exe" --verify-tag --repo $repo @flags --title $displayName --notes-file $notesFile
    }
    $release = (Invoke-Checked gh api "repos/$repo/releases/tags/$tag") -join "`n" | ConvertFrom-Json
    $url = "https://github.com/$repo/releases/download/$tag/SerialTool.exe"
    $asset = $release.assets[0]
    if ($release.tag_name -cne $tag -or $release.draft -or $release.prerelease -ne $preview -or $release.assets.Count -ne 1 -or
        $asset.name -cne 'SerialTool.exe' -or $asset.digest -ne "sha256:$digest" -or $asset.browser_download_url -cne $url -or
        $asset.size -ne (Get-Item -LiteralPath $binary).Length -or ($release.body.Replace("`r","").Trim() -cne $notes.Trim())) {
        throw 'GitHub 渠道、更新说明或附件不匹配'
    }
    $download = "$root\target\verify-$tag.exe"
    Invoke-Checked curl.exe -fSsL --retry 3 --retry-all-errors --connect-timeout 12 --max-time 120 --output $download $url
    if ((Get-FileHash -LiteralPath $download -Algorithm SHA256).Hash -ne $digest -or
        (Get-Item -LiteralPath $download).VersionInfo.ProductVersion -ne $label) { throw '公开下载文件校验失败' }
    $expected = if ($preview) { $state.stable } else { $tag }
    if ((Invoke-Checked gh api "repos/$repo/releases/latest" --jq .tag_name) -ne $expected) { throw 'GitHub 正式版标记不符' }
    if (!$preview) { & "$PSScriptRoot\deploy-vps.ps1" -App serial-tool -SerialToolVersion $label }
    $mirror = Invoke-RestMethod -Uri 'https://app.cor2m4tes.com/serial-tool/manifest.json' -TimeoutSec 20
    if ($mirror.tagName -ne $expected) { throw '官方镜像版本不符' }
    Update-ReleaseKnowledge $tag $short $digest $notes $expected
    Remove-Item -LiteralPath $pending
    Write-Host "$kind $tag 发布完成，SHA-256 $digest" -ForegroundColor Green
    Write-Host $release.html_url
    Write-Host $url
} finally {
    $mutex.ReleaseMutex()
    $mutex.Dispose()
}
