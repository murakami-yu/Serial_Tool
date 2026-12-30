# Shared release planning, local checks and verification. No side effects on import.
function Invoke-Checked {
    $exe = $args[0]
    $params = @($args | Select-Object -Skip 1)
    & $exe @params
    if ($LASTEXITCODE -ne 0) { throw "$exe $($params[0]) 失败，退出码 $LASTEXITCODE" }
}

function Get-ReleaseLabel([string]$Channel, [version]$Workspace, [version]$Stable, [string[]]$Tags, [string]$Version) {
    $base = $Workspace
    if ($Version) {
        if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw '版本应为 X.Y.Z' }
        $base = [version]$Version
    } elseif ($Workspace -eq $Stable) {
        $base = [version]::new($Stable.Major, $Stable.Minor, $Stable.Build + 1)
    }
    if ($base -le $Stable -or $base -lt $Workspace) { throw "无法从 $Workspace 向 $base 发布，当前正式版为 $Stable" }
    if ($Channel -eq 'Stable') { return $base.ToString() }
    $pattern = '^v' + [regex]::Escape($base.ToString()) + '-preview\.(\d+)$'
    $next = 1
    foreach ($t in $Tags) {
        if ($t -match $pattern) { $next = [Math]::Max($next, 1 + [int]$Matches[1]) }
    }
    return "$base-preview.$next"
}

function Get-ReadmeUpdate([string]$Text, [string]$Tag, [bool]$Preview) {
    $stableLine = '(?m)^\*\*当前公开版本：[^\r\n]+'
    $previewLine = '(?m)^\*\*预览版 [^\r\n]+(\r?\n){0,2}'
    if ($Text -notmatch $stableLine) { throw 'README 缺少当前公开版本行' }
    $text = $Text -replace $previewLine, ''
    if ($Preview) {
        $nl = if ($text.Contains("`r`n")) { "`r`n" } else { "`n" }
        $base = 'https://github.com/murakami-yu/Serial_Tool/releases'
        $line = "**预览版 [$Tag]($base/tag/$Tag)** · [下载 Windows x64 单文件]($base/download/$Tag/SerialTool.exe) · 也可在应用更新设置中开启「接收预览版」，使用自动或 GitHub 更新源。"
        return [regex]::Replace($text, $stableLine, {param($m) $m.Value + $nl + $nl + $line})
    }
    return [regex]::Replace($text, $stableLine, {param($m) $m.Value -replace 'v\d+\.\d+\.\d+', $Tag})
}

function Set-ReleaseFiles([string]$Tag, [bool]$Preview, [string]$Workspace) {
    $version = $Tag.Substring(1)
    if (!$Preview -and $Workspace -ne $version) {
        $rootManifest = [IO.File]::ReadAllText("$root\Cargo.toml")
        $lockFile = [IO.File]::ReadAllText("$root\Cargo.lock")
        $old = [regex]::Escape($Workspace)
        $rootManifest = $rootManifest -replace ('(?m)(^\[workspace\.package\]\s+version\s*=\s*")' + $old + '"'), ('${1}' + $version + '"')
        $lockFile = $lockFile -replace ('(?m)(^name = "serialtool-[^"]+"\r?\nversion = ")' + $old + '"'), ('${1}' + $version + '"')
        [IO.File]::WriteAllText("$root\Cargo.toml", $rootManifest, $utf8)
        [IO.File]::WriteAllText("$root\Cargo.lock", $lockFile, $utf8)
    }
    $readme = Get-ReadmeUpdate ([IO.File]::ReadAllText("$root\README.md")) $Tag $Preview
    [IO.File]::WriteAllText("$root\README.md", $readme, $utf8)
}

function Get-ReleaseNotes([string]$File, [string]$Since, [bool]$Preview) {
    if (Test-Path -LiteralPath $File) {
        $lines = @(Get-Content -LiteralPath $File -Encoding UTF8 | Where-Object { $_.Trim() })
    } else {
        # UI decisions already describe the changes from the user's point of view.
        $changes = Invoke-Checked git diff --unified=0 $Since '--' 'Docs/UI_Redesign/决策记录.md'
        $lines = @($changes | ForEach-Object {
            if ($_ -match '^\+\| \d+ \| \*\*([^*]+)\*\*。([^。|]+)。') {
                "- $($Matches[1])，$($Matches[2])。"
            }
        } | Select-Object -Last 5)
        if ($lines.Count -lt 2) {
            $subjects = Invoke-Checked git log --no-merges '--format=%s' "$Since..HEAD"
            foreach ($s in $subjects) {
                if ($s -match '^(修复|优化|新增|改进|完善|支持|调整)[^/\\]{3,64}$') {
                    $lines += "- $($s.TrimEnd('。'))。"
                    if ($lines.Count -eq 5) { break }
                }
            }
        }
        if ($lines.Count -lt 2) {
            $files = @(Invoke-Checked git diff --name-only $Since)
            $areas = @('串口连接和收发','终端会话','图表显示','外观与界面','在线更新','诊断与反馈','多设备调试','模板编辑','工具箱')
            $patterns = @('serial\.rs|debug_view|connect_manager','terminal|pty\.rs|ssh\.rs','chart|waveform','serialtool-ui','update','diagnostic|support_flyout','ultra|devices','template','toolkit')
            for ($i=0; $i -lt $areas.Count -and $lines.Count -lt 2; $i++) {
                if ($files -match $patterns[$i]) { $lines += "- 改进$($areas[$i])体验。" }
            }
        }
        if (!$lines.Count) {
            $lines += if ($Preview) { '- 发布 Windows 单文件预览版，支持保留原有配置进行试用。' } else { '- 发布 Windows 单文件正式版，支持保留原有配置升级。' }
        }
        if ($lines.Count -lt 2) {
            $lines += if ($Preview) { '- 可在更新设置中开启「接收预览版」，继续获取测试更新。' } else { '- 可使用应用内更新或下载单文件程序更新到本版。' }
        }
    }
    if ($lines.Count -lt 2 -or $lines.Count -gt 5 -or ($lines -notmatch '^- \S.{2,100}$') -or ($lines -match '(?i)sha-?256|\.rs\b|\.ps1\b|测试通过|[a-f0-9]{40}')) {
        throw "请在 $File 准备 2～5 条以「- 」开头的简短中文更新说明，然后重新启动。"
    }
    return ($lines -join "`n") + "`n"
}

function Invoke-CargoGate {
    $params = $args
    $warnings = 0
    $passed = 0
    Write-Host "cargo $params" -ForegroundColor Cyan
    # Windows PowerShell represents native stderr as ErrorRecord, even on success.
    $ErrorActionPreference = 'Continue'
    & cargo @params 2>&1 | ForEach-Object {
        $line = $_.ToString()
        if ($line -match '^warning(\[.*\])?:') { $warnings++ }
        if ($line -match '^test result: ok\. (\d+) passed') { $passed += [int]$Matches[1] }
        if ($line -notmatch '^test .* \.\.\. ok$') { Write-Host $line }
    }
    if ($LASTEXITCODE -ne 0 -or $warnings) { throw "cargo $params 未通过，警告 $warnings 条" }
    if ($params[0] -eq 'test') {
        if (!$passed) { throw '没有执行测试' }
        Write-Host "$passed 项测试通过" -ForegroundColor Green
    }
}

function Assert-OfficialEndpoint([string]$Path) {
    $binary = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($Path))
    foreach ($expected in @('https://serialtool-intake.cor2m4tes.workers.dev', 'https://app.cor2m4tes.com/serial-tool-feedback')) {
        if (!$binary.Contains($expected)) { throw "发布产物缺少官方地址 $expected" }
    }
}

function Test-ReleaseApp([string]$Path, [string]$Label, [string]$Sha, [string]$Mode) {
    $dir = Join-Path ([IO.Path]::GetTempPath()) ('SerialTool-QA-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $dir | Out-Null
    $copy = Join-Path $dir 'SerialTool.exe'
    Copy-Item -LiteralPath $Path -Destination $copy
    if ((Get-Item -LiteralPath $copy).VersionInfo.ProductVersion -ne $Label) { throw '应用版本号不符' }
    Assert-OfficialEndpoint $copy
    $arguments = @('--config-dir', ('"' + $dir + '\IsolatedConfig"'), $Mode, ('"' + $dir + '\screens"'))
    $proc = Start-Process -FilePath $copy -WorkingDirectory $dir -WindowStyle Hidden -ArgumentList $arguments -PassThru
    if (!$proc.WaitForExit(65000) -or $proc.ExitCode -ne 0) { throw "应用自检失败，详见 $dir" }
    $logs = Get-ChildItem -LiteralPath $dir -Recurse -Filter '*.log' | ForEach-Object {Get-Content -LiteralPath $_.FullName -Encoding UTF8}
    if (!($logs -match [regex]::Escape("v$Label starting (sha=$Sha")) -or !($logs -match 'Serial Tool exited cleanly') -or
        @(Get-ChildItem -LiteralPath "$dir\screens" -Filter '*.png' | Where-Object Length -gt 0).Count -ne 10) {
        throw "启动版本、退出状态或界面截图校验失败，详见 $dir"
    }
    Write-Host "界面自检通过 $dir"
}

function Update-ReleaseKnowledge([string]$Tag, [string]$HeadSha, [string]$Digest, [string]$Notes, [string]$StableTag) {
    $kb = Join-Path $root '..\Knowledge'
    $project = Join-Path $kb 'root\Serial_Tool.md'
    if (!(Test-Path -LiteralPath $project)) {
        $kb = Join-Path $root '知识库'
        $project = Join-Path $kb '项目\Serial_Tool.md'
    }
    if (!(Test-Path -LiteralPath $project)) { return }
    $homeFile = Join-Path $kb 'HOME.md'
    $text = [IO.File]::ReadAllText($project)
    $index = [IO.File]::ReadAllText($homeFile)
    $date = Get-Date -Format 'yyyy-MM-dd'
    $status = "正式版 ``$StableTag``"
    if ($Tag -ne $StableTag) { $status += " · [预览版 $Tag](https://github.com/$repo/releases/tag/$Tag)" }
    $link = "https://github.com/$repo/releases/download/$Tag/SerialTool.exe"
    $title = ($Notes -split "`n")[0].Substring(2)
    $statusLine = "> **状态** · $status 已发布 · **更新日期** ``$date``"
    $section = '## 5. 路线图与联调记录'
    if (!$text.Contains($section) -or $text -notmatch '(?m)^> \*\*状态\*\*' -or $index -notmatch '(?m)^\| \*\*Serial Tool\*\*') {
        throw "知识库格式已变化，请检查 $project"
    }
    $text = $text -replace '(?m)^> \*\*状态\*\*[^\r\n]*', $statusLine
    if (!$text.Contains("**$Tag**")) {
        $entry = "- **$Tag**（提交 ``$HeadSha``）。Rust / egui，Windows 单文件。[GitHub 下载]($link) 已回下载核验，SHA-256 为 ``$Digest``。官方镜像为 $StableTag。"
        $text = $text.Replace($section, "$section`n`n$entry`n" + $Notes.Trim())
    }
    $relative = $project.Substring($kb.Length + 1).Replace('\','/')
    $row = "| **Serial Tool** | $status | [$relative]($relative) | $title 官方镜像为 $StableTag。 |"
    $index = [regex]::Replace($index, '(?m)^\| \*\*Serial Tool\*\*[^\r\n]*', { $row })
    [IO.File]::WriteAllText($project, $text, $utf8)
    [IO.File]::WriteAllText($homeFile, $index, $utf8)
}
