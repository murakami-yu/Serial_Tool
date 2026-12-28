# Run after the stable GitHub release. All private SSH aliases stay outside Git.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('serial-tool')][string]$App,
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$SerialToolVersion,
    [string]$JumpHost = $env:SERIALTOOL_VPS_JUMP,
    [switch]$VerifyOnly
)

$ErrorActionPreference = 'Stop'
if ($JumpHost -and $JumpHost -notmatch '^[A-Za-z0-9][A-Za-z0-9_.@-]*$') {
    throw 'Invalid SSH jump host'
}
$tag = "v$SerialToolVersion"
$exe = Get-Item -LiteralPath (Join-Path $PSScriptRoot "../dist/$tag/SerialTool.exe")
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe.FullName).Hash.ToLowerInvariant()
$utf8 = [System.Text.UTF8Encoding]::new($false)
$originalEncoding = [Console]::OutputEncoding
try {
    [Console]::OutputEncoding = $utf8
    $json = & gh release view $tag --repo murakami-yu/Serial_Tool --json name,tagName,body,publishedAt,url,isDraft,isPrerelease,assets
    if ($LASTEXITCODE -ne 0) { throw "Cannot read GitHub Release $tag" }
    $release = ($json -join [Environment]::NewLine) | ConvertFrom-Json
} finally {
    [Console]::OutputEncoding = $originalEncoding
}
$assets = @($release.assets | Where-Object { $_.name -ceq 'SerialTool.exe' })
if ($release.tagName -cne $tag -or $release.isDraft -or $release.isPrerelease -or
    $assets.Count -ne 1 -or $assets[0].size -ne $exe.Length -or
    $assets[0].digest -ne "sha256:$hash") {
    throw 'Expected a published stable GitHub release with the exact local executable'
}
$manifest = [ordered]@{
    schemaVersion = 1
    appName = 'Serial Tool'
    version = $SerialToolVersion
    tagName = $tag
    title = $release.name
    channel = 'stable'
    prerelease = $false
    publishedAt = $release.publishedAt
    releaseNotes = $release.body.Trim()
    htmlUrl = $release.url
    packages = @([ordered]@{
        rid = 'win-x64'
        assetName = $exe.Name
        url = './latest/SerialTool.exe'
        sha256 = $hash
        sizeBytes = $exe.Length
        selfContained = $true
    })
} | ConvertTo-Json -Depth 5

# The alias ai-vps can live on the jump host. No agent forwarding is required.
$ssh = @('-T', '-o', 'BatchMode=yes', '-o', 'ConnectTimeout=10')
if ($JumpHost) { $ssh += @($JumpHost, 'ssh') + $ssh }
$ssh += @('ai-vps', 'python3', '-')
$remote = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'deploy-serial-tool.py'), $utf8)
$remote = $remote.Replace('__MANIFEST__', [Convert]::ToBase64String($utf8.GetBytes($manifest)))
if (!$VerifyOnly) {
    $remote = $remote.Replace('__EXECUTABLE__', [Convert]::ToBase64String([IO.File]::ReadAllBytes($exe.FullName)))
} else {
    $remote = $remote.Replace('__EXECUTABLE__', '')
}
$proc = [Diagnostics.Process]::new()
$proc.StartInfo.FileName = (Get-Command ssh.exe).Source
$proc.StartInfo.Arguments = $ssh -join ' '
$proc.StartInfo.UseShellExecute = $false
$proc.StartInfo.CreateNoWindow = $true
$proc.StartInfo.RedirectStandardInput = $true
try {
    if (!$proc.Start()) { throw 'Could not start SSH' }
    $data = $utf8.GetBytes($remote)
    $proc.StandardInput.BaseStream.Write($data, 0, $data.Length)
    $proc.StandardInput.Close()
    $proc.WaitForExit()
    if ($proc.ExitCode -ne 0) { throw "Mirror transaction failed ($($proc.ExitCode))" }
} finally {
    $proc.Dispose()
}

# Verify the public endpoints separately, including the actual bytes served.
$base = 'https://app.cor2m4tes.com/serial-tool'
$tmp = [IO.Path]::GetTempFileName()
try {
    $client = [Net.WebClient]::new()
    $client.Encoding = $utf8
    $online = $client.DownloadString("$base/manifest.json") | ConvertFrom-Json
    $shaFile = $client.DownloadString("$base/latest/SerialTool.exe.sha256").Trim()
    $client.DownloadFile("$base/latest/SerialTool.exe", $tmp)
    if ($online.version -ne $SerialToolVersion -or $online.tagName -ne $tag -or
        $online.packages[0].sha256 -ne $hash -or $online.packages[0].sizeBytes -ne $exe.Length -or
        $shaFile -ne "$hash  SerialTool.exe" -or (Get-FileHash -LiteralPath $tmp).Hash -ne $hash) {
        throw 'Public mirror verification failed'
    }
    Write-Output "Verified $tag, $($exe.Length) bytes, SHA-256 $hash"
} finally {
    if ($client) { $client.Dispose() }
    Remove-Item -LiteralPath $tmp -Force
}
