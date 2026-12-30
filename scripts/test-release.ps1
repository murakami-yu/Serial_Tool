#Requires -Version 5.1
# Offline fixtures only. Never invokes Git, GitHub, the deployment script or a real vault.
$ErrorActionPreference = 'Stop'
$utf8 = [Text.UTF8Encoding]::new($false)
. "$PSScriptRoot\release-tools.ps1"
function Assert-ReleaseTest([bool]$Condition, [string]$Message) {
    if (!$Condition) { throw $Message }
}
function Test-ArgumentList { $args.Count; $args[0] }
$LASTEXITCODE = 0
$received = @(Invoke-Checked Test-ArgumentList 'write-tree')
Assert-ReleaseTest ($received.Count -eq 2 -and $received[0] -eq 1 -and $received[1] -eq 'write-tree') '单个参数须完整传递'
$tags = @('v1.9.4-preview.9', 'v1.9.4-preview.10', 'v1.9.3-preview.12')
Assert-ReleaseTest ((Get-ReleaseLabel Preview 1.9.4 1.9.3 $tags) -eq '1.9.4-preview.11') '预览序号应按数字递增'
Assert-ReleaseTest ((Get-ReleaseLabel Stable 1.9.4 1.9.3 $tags) -eq '1.9.4') '预览转正式版'
Assert-ReleaseTest ((Get-ReleaseLabel Preview 1.9.4 1.9.4 $tags) -eq '1.9.5-preview.1') '新一轮预览'
Assert-ReleaseTest ((Get-ReleaseLabel Stable 1.9.4 1.9.4 $tags) -eq '1.9.5') '修订版递增'
$rejected = $false
try { Get-ReleaseLabel Stable 1.9.4 1.9.4 $tags 1.9.3 } catch { $rejected = $true }
Assert-ReleaseTest $rejected '拒绝降级'

$dir = Join-Path ([IO.Path]::GetTempPath()) ('SerialTool-ReleaseTest-' + [guid]::NewGuid().ToString('N'))
$root = Join-Path $dir 'SerialTool'
$kbDir = Join-Path $dir 'Knowledge'
$repo = 'example/test'
New-Item -ItemType Directory -Path $root,"$kbDir\root" -Force | Out-Null
try {
    $fake = Join-Path $dir 'sample.bin'
    [IO.File]::WriteAllText($fake, 'http://127.0.0.1:1234', $utf8)
    $rejected = $false
    try { Assert-OfficialEndpoint $fake } catch { $rejected = $true }
    Assert-ReleaseTest $rejected '缺少官方地址时应中止发布'
    [IO.File]::WriteAllText($fake, 'https://serialtool-intake.cor2m4tes.workers.dev', $utf8)
    $rejected = $false
    try { Assert-OfficialEndpoint $fake } catch { $rejected = $true }
    Assert-ReleaseTest $rejected '仅有日志服务时应中止发布'
    [IO.File]::AppendAllText($fake, ' https://app.cor2m4tes.com/serial-tool-feedback', $utf8)
    Assert-OfficialEndpoint $fake
    $line = '**当前公开版本：v1.9.4** [下载](/v1.9.4/SerialTool.exe)'
    [IO.File]::WriteAllText("$root\README.md", "$line`n`n## 功能", $utf8)
    [IO.File]::WriteAllText("$root\Cargo.toml", "[workspace.package]`nversion = `"1.9.4`"`n", $utf8)
    $lock = "name = `"serialtool-app`"`nversion = `"1.9.4`"`nname = `"other`"`nversion = `"1.9.4`""
    [IO.File]::WriteAllText("$root\Cargo.lock", $lock, $utf8)
    Set-ReleaseFiles v1.9.5-preview.1 $true 1.9.4
    Set-ReleaseFiles v1.9.5-preview.2 $true 1.9.4
    $readme = [IO.File]::ReadAllText("$root\README.md")
    Assert-ReleaseTest ($readme.StartsWith($line) -and $readme.Contains('v1.9.5-preview.2/SerialTool.exe') -and !$readme.Contains('preview.1')) '预览发布仅更新预览链接'
    Assert-ReleaseTest ([IO.File]::ReadAllText("$root\Cargo.lock") -ceq $lock) '预览版保留工作区版本'
    Set-ReleaseFiles v1.9.5 $false 1.9.4
    $readme = [IO.File]::ReadAllText("$root\README.md")
    Assert-ReleaseTest ($readme.Contains('/v1.9.5/SerialTool.exe') -and !$readme.Contains('preview') -and $readme.Contains('## 功能')) '正式版更新下载链接'
    Assert-ReleaseTest ([IO.File]::ReadAllText("$root\Cargo.toml").Contains('version = "1.9.5"')) '更新工作区版本'
    Assert-ReleaseTest ([IO.File]::ReadAllText("$root\Cargo.lock") -ceq $lock.Replace("1.9.4`"`nname","1.9.5`"`nname")) '仅更新项目包版本'

    [IO.File]::WriteAllText("$root\notes.md", "- 第一项改进。`r`n- 第二项改进。`r`n", $utf8)
    $notes = Get-ReleaseNotes "$root\notes.md" v1.9.4 $true
    [IO.File]::WriteAllText("$kbDir\HOME.md", '| **Serial Tool** | old |', $utf8)
    [IO.File]::WriteAllText("$kbDir\root\Serial_Tool.md", "> **状态** old`n## 5. 路线图与联调记录`n", $utf8)
    1..2 | ForEach-Object { Update-ReleaseKnowledge v1.9.5-preview.1 123abcd abc $notes v1.9.4 }
    $projectText = [IO.File]::ReadAllText("$kbDir\root\Serial_Tool.md")
    Assert-ReleaseTest ([regex]::Matches($projectText, '第一项改进').Count -eq 1) '断点续发不重复记入知识库'
    Assert-ReleaseTest ([IO.File]::ReadAllText("$kbDir\HOME.md").Contains('(root/Serial_Tool.md)')) '知识库索引链接'
    Write-Host '发布脚本离线测试通过' -ForegroundColor Green
} finally {
    $dir = (Resolve-Path -LiteralPath $dir).ProviderPath
    if ((Split-Path -Parent $dir) -eq [IO.Path]::GetTempPath().TrimEnd('\') -and
        (Split-Path -Leaf $dir) -match '^SerialTool-ReleaseTest-[0-9a-f]{32}$') {
        Remove-Item -LiteralPath $dir -Recurse -Force
    }
}
