using System.Buffers.Binary;
using System.Runtime.InteropServices;
using SerialTool.Core.Updating;
using Xunit;

namespace SerialTool.Core.Tests;

public sealed class UpdatingTests
{
    [Theory]
    [InlineData("1.6.0", 1, 6, 0, 0, "", "")]
    [InlineData("v1.6.0", 1, 6, 0, 0, "", "")]
    [InlineData("V1.7.0-preview.4+b4d6d30", 1, 7, 0, 0, "preview.4", "b4d6d30")]
    [InlineData("1.6.0-preview", 1, 6, 0, 0, "preview", "")]
    [InlineData("1.6.0.2", 1, 6, 0, 2, "", "")]
    [InlineData("2.0", 2, 0, 0, 0, "", "")]
    public void AppSemVer_TryParse_ValidFormats(
        string raw,
        int major,
        int minor,
        int patch,
        int rev,
        string prerelease,
        string buildMeta)
    {
        Assert.True(AppSemVer.TryParse(raw, out var v));
        Assert.Equal(major, v.Major);
        Assert.Equal(minor, v.Minor);
        Assert.Equal(patch, v.Patch);
        Assert.Equal(rev, v.Revision);
        Assert.Equal(prerelease, v.Prerelease);
        Assert.Equal(buildMeta, v.BuildMetadata);
        Assert.Equal(!string.IsNullOrEmpty(prerelease), v.IsPrerelease);
    }

    [Theory]
    [InlineData(null)]
    [InlineData("")]
    [InlineData("   ")]
    [InlineData("v")]
    [InlineData("1")]
    [InlineData("1.2.3.4.5")]
    [InlineData("1.2.3-")]
    [InlineData("1.2.3-preview..2")]
    [InlineData("1.2.3+")]
    [InlineData("abc.def.ghi")]
    [InlineData("-1.0.0")]
    public void AppSemVer_TryParse_InvalidFormats_ReturnFalse(string? raw)
    {
        Assert.False(AppSemVer.TryParse(raw, out _));
    }

    [Fact]
    public void AppSemVer_Ordering_FollowsSemVerPrecedence()
    {
        var ordered = new[]
        {
            AppSemVer.Parse("v1.5.22"),
            AppSemVer.Parse("v1.6.0-1"),
            AppSemVer.Parse("v1.6.0-alpha"),
            AppSemVer.Parse("v1.6.0-preview"),
            AppSemVer.Parse("v1.6.0-preview.2"),
            AppSemVer.Parse("v1.6.0-preview.3"),
            AppSemVer.Parse("v1.6.0-preview.4"),
            AppSemVer.Parse("v1.6.0-preview.10"),
            AppSemVer.Parse("v1.6.0+abc1234"),
            AppSemVer.Parse("v1.6.0.1"),
            AppSemVer.Parse("v1.7.0-preview.1"),
            AppSemVer.Parse("v1.7.0"),
        };

        for (var i = 0; i < ordered.Length - 1; i++)
        {
            Assert.True(ordered[i] < ordered[i + 1], $"Expected {ordered[i]} < {ordered[i + 1]}");
            Assert.True(ordered[i + 1] > ordered[i], $"Expected {ordered[i + 1]} > {ordered[i]}");
            Assert.NotEqual(ordered[i], ordered[i + 1]);
        }
    }

    [Fact]
    public void AppSemVer_BuildMetadata_IgnoredInEqualityAndComparison()
    {
        var a = AppSemVer.Parse("1.6.0+sha111");
        var b = AppSemVer.Parse("v1.6.0+sha222");
        var c = AppSemVer.Parse("1.6.0.0");

        Assert.Equal(a, b);
        Assert.Equal(a, c);
        Assert.Equal(0, a.CompareTo(b));
        Assert.Equal("1.6.0", a.ToNormalizedString());
        Assert.Equal("v1.6.0", a.ToTagString());
    }

    [Theory]
    [InlineData("sha256:394A4A6480D7EE065F2359037FEA0142F9D61F4BE3F2A2AFCB8B8DEE38C2559D", true, "394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d")]
    [InlineData("394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d", true, "394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d")]
    [InlineData("sha256:short", false, "")]
    [InlineData("md5:394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d", false, "")]
    [InlineData("", false, "")]
    public void GitHubReleaseParser_TryExtractSha256Hex(string digest, bool expectedOk, string expectedHex)
    {
        var ok = GitHubReleaseParser.TryExtractSha256Hex(digest, out var hex);
        Assert.Equal(expectedOk, ok);
        Assert.Equal(expectedHex, hex);
    }

    [Fact]
    public void GitHubReleaseParser_SingleReleaseJson_ExtractsCandidateAndDigest()
    {
        const string json = """
        {
          "tag_name": "v1.7.0",
          "name": "Serial Tool v1.7.0 — 在线自更新正式版",
          "body": "## 新特性\n- 支持在线检测与下载更新",
          "draft": false,
          "prerelease": false,
          "html_url": "https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.7.0",
          "published_at": "2026-12-07T01:00:00Z",
          "assets": [
            {
              "name": "SerialTool_v1.7.0_win-arm64.exe",
              "size": 70000000,
              "browser_download_url": "https://github.com/murakami-yu/Serial_Tool/releases/download/v1.7.0/SerialTool_v1.7.0_win-arm64.exe",
              "digest": "sha256:1111111111111111111111111111111111111111111111111111111111111111"
            },
            {
              "name": "SerialTool_v1.7.0_win-x64.exe",
              "size": 76281775,
              "browser_download_url": "https://github.com/murakami-yu/Serial_Tool/releases/download/v1.7.0/SerialTool_v1.7.0_win-x64.exe",
              "digest": "sha256:394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d"
            }
          ]
        }
        """;

        Assert.True(GitHubReleaseParser.TryParseSingleReleaseJson(json, Architecture.X64, out var x64));
        Assert.NotNull(x64);
        Assert.Equal(AppSemVer.Parse("1.7.0"), x64!.Version);
        Assert.Equal("SerialTool_v1.7.0_win-x64.exe", x64.AssetName);
        Assert.Equal(76281775, x64.AssetSize);
        Assert.Equal("394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d", x64.Sha256Hex);
        Assert.False(x64.IsPrerelease);

        Assert.True(GitHubReleaseParser.TryParseSingleReleaseJson(json, Architecture.Arm64, out var arm));
        Assert.Equal("SerialTool_v1.7.0_win-arm64.exe", arm!.AssetName);
    }

    [Fact]
    public void GitHubReleaseParser_SingleReleaseJson_FixedAssetName_WorksAcrossArchitectures()
    {
        const string json = """
        {
          "tag_name": "v1.7.1",
          "name": "Serial Tool v1.7.1",
          "body": "固定发布包名测试",
          "draft": false,
          "prerelease": false,
          "html_url": "https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.7.1",
          "published_at": "2026-12-07T02:00:00Z",
          "assets": [
            {
              "name": "SerialTool.exe",
              "size": 76320000,
              "browser_download_url": "https://github.com/murakami-yu/Serial_Tool/releases/download/v1.7.1/SerialTool.exe",
              "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            }
          ]
        }
        """;

        foreach (var arch in new[] { Architecture.X64, Architecture.Arm64, Architecture.X86 })
        {
            Assert.True(GitHubReleaseParser.TryParseSingleReleaseJson(json, arch, out var candidate));
            Assert.NotNull(candidate);
            Assert.Equal(AppSemVer.Parse("1.7.1"), candidate!.Version);
            Assert.Equal("SerialTool.exe", candidate.AssetName);
            Assert.Equal("https://github.com/murakami-yu/Serial_Tool/releases/download/v1.7.1/SerialTool.exe", candidate.DownloadUrl);
            Assert.Equal("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", candidate.Sha256Hex);
        }
    }

    [Fact]
    public void GitHubReleaseParser_SelectBestExeAsset_FixedGenericAssetWithOptionalArm64()
    {
        var assets = new[]
        {
            new GitHubReleaseAssetDto
            {
                Name = "SerialTool-arm64.exe",
                Size = 70_000_000,
                BrowserDownloadUrl = "https://github.com/murakami-yu/Serial_Tool/releases/download/v1.8.0/SerialTool-arm64.exe",
            },
            new GitHubReleaseAssetDto
            {
                Name = "SerialTool.exe",
                Size = 76_000_000,
                BrowserDownloadUrl = "https://github.com/murakami-yu/Serial_Tool/releases/download/v1.8.0/SerialTool.exe",
            },
        };

        Assert.Equal("SerialTool.exe", GitHubReleaseParser.SelectBestExeAsset(assets, Architecture.X64)?.Name);
        Assert.Equal("SerialTool-arm64.exe", GitHubReleaseParser.SelectBestExeAsset(assets, Architecture.Arm64)?.Name);
    }

    [Fact]
    public void GitHubReleaseParser_RejectsUntrustedDownloadDomain()
    {
        const string json = """
        {
          "tag_name": "v1.8.0",
          "draft": false,
          "prerelease": false,
          "assets": [
            {
              "name": "SerialTool_v1.8.0_win-x64.exe",
              "size": 1024,
              "browser_download_url": "http://evil.example.com/SerialTool_v1.8.0_win-x64.exe"
            }
          ]
        }
        """;

        Assert.False(GitHubReleaseParser.TryParseSingleReleaseJson(json, Architecture.X64, out _));
    }

    [Fact]
    public void GitHubReleaseParser_RedirectFallback_ConstructsOfficialReleaseUrl()
    {
        var redirect = new Uri("https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.7.2");
        Assert.True(GitHubReleaseParser.TryCreateFromLatestRedirectLocation(
            redirect, "murakami-yu", "Serial_Tool", Architecture.X64, out var c));
        Assert.NotNull(c);
        Assert.True(c!.IsFallbackRedirect);
        Assert.Equal(AppSemVer.Parse("1.7.2"), c.Version);
        Assert.Equal("SerialTool.exe", c.AssetName);
        Assert.Equal("https://github.com/murakami-yu/Serial_Tool/releases/download/v1.7.2/SerialTool.exe", c.DownloadUrl);
        Assert.Null(c.Sha256Hex);
    }

    [Fact]
    public void UpdatePlanResolver_SelectAvailableUpdate_RespectsChannelAndSkippedVersion()
    {
        var candidates = new[]
        {
            MakeCandidate("v1.6.0", prerelease: false),
            MakeCandidate("v1.7.0-preview.1", prerelease: true),
            MakeCandidate("v1.7.0-preview.2", prerelease: true),
            MakeCandidate("v1.6.1", prerelease: false),
        };

        var current = AppSemVer.Parse("1.6.0");

        // 1. 仅正式版通道：应选出 1.6.1，忽略 1.7.0-preview.*
        var stableOnly = UpdatePlanResolver.SelectAvailableUpdate(current, candidates, includePrerelease: false);
        Assert.NotNull(stableOnly);
        Assert.Equal(AppSemVer.Parse("1.6.1"), stableOnly!.Version);

        // 2. 开启预览版通道：应选出最高的 1.7.0-preview.2
        var withPreview = UpdatePlanResolver.SelectAvailableUpdate(current, candidates, includePrerelease: true);
        Assert.NotNull(withPreview);
        Assert.Equal(AppSemVer.Parse("1.7.0-preview.2"), withPreview!.Version);

        // 3. 自动检查命中跳过版本时静默忽略，手动检查（ignoreSkippedVersion=true）仍展示
        var skippedAuto = UpdatePlanResolver.SelectAvailableUpdate(
            current, candidates, includePrerelease: false, skippedVersion: "1.6.1", ignoreSkippedVersion: false);
        Assert.Null(skippedAuto);

        var skippedManual = UpdatePlanResolver.SelectAvailableUpdate(
            current, candidates, includePrerelease: false, skippedVersion: "1.6.1", ignoreSkippedVersion: true);
        Assert.NotNull(skippedManual);
        Assert.Equal(AppSemVer.Parse("1.6.1"), skippedManual!.Version);
    }

    [Fact]
    public void UpdatePlanResolver_PreviewUserUpgradesToOfficialStableEvenWhenPreviewToggleOff()
    {
        var current = AppSemVer.Parse("1.7.0-preview.4");
        var candidates = new[] { MakeCandidate("v1.7.0", prerelease: false) };

        var next = UpdatePlanResolver.SelectAvailableUpdate(current, candidates, includePrerelease: false);
        Assert.NotNull(next);
        Assert.Equal(AppSemVer.Parse("1.7.0"), next!.Version);
    }

    [Theory]
    [InlineData(@"D:\Tools\SerialTool.exe", "SerialTool.exe", "1.7.1", "SerialTool.exe")]
    [InlineData(@"D:\Tools\Serial Tool.exe", "SerialTool.exe", "1.7.1", "Serial Tool.exe")]
    [InlineData(@"D:\Tools\串口调试助手.exe", "SerialTool.exe", "1.7.1", "串口调试助手.exe")]
    [InlineData(@"D:\Tools\SerialTool_v1.7.0_win-x64.exe", "SerialTool.exe", "1.7.1", "SerialTool.exe")]
    [InlineData(@"D:\Tools\SerialTool_v1.6.0-preview.4_win-x64.exe", "SerialTool.exe", "1.7.1", "SerialTool.exe")]
    [InlineData(@"D:\Tools\SerialTool_v1.6.0_win-x64.exe", "SerialTool_v1.7.0_win-x64.exe", "1.7.0", "SerialTool_v1.7.0_win-x64.exe")]
    [InlineData(@"D:\Tools\SerialTool_v1.7.0_win-x64.exe", "../evil.txt", "1.7.1", "SerialTool.exe")]
    [InlineData(@"D:\Tools\SerialTool_v1.7.0_win-x64.exe", null, "1.7.1", "SerialTool.exe")]
    public void UpdatePlanResolver_ResolveTargetExecutableFileName_SmartStrategy(
        string currentPath,
        string? remoteAsset,
        string newVer,
        string expectedFileName)
    {
        var actual = UpdatePlanResolver.ResolveTargetExecutableFileName(
            currentPath, remoteAsset, AppSemVer.Parse(newVer));
        Assert.Equal(expectedFileName, actual);
    }

    [Fact]
    public void UpdatePlanResolver_IsValidWindowsExecutableHeader_DetectsValidPeAndRejectsHtml()
    {
        var fakePe = new byte[256];
        fakePe[0] = (byte)'M';
        fakePe[1] = (byte)'Z';
        BinaryPrimitives.WriteInt32LittleEndian(fakePe.AsSpan(0x3C, 4), 0x80);
        fakePe[0x80] = (byte)'P';
        fakePe[0x81] = (byte)'E';
        fakePe[0x82] = 0;
        fakePe[0x83] = 0;
        BinaryPrimitives.WriteUInt16LittleEndian(fakePe.AsSpan(0x84, 2), 0x8664); // AMD64

        Assert.True(UpdatePlanResolver.IsValidWindowsExecutableHeader(fakePe));

        var htmlPortal = "<!DOCTYPE html><html><body>Login Required</body></html>"u8.ToArray();
        Assert.False(UpdatePlanResolver.IsValidWindowsExecutableHeader(htmlPortal));
    }

    [Fact]
    public void MirrorManifestParser_ValidManifest_ResolvesRelativeUrlAndSha256()
    {
        const string json = """
        {
          "schemaVersion": 1,
          "appName": "Serial Tool",
          "version": "1.8.4",
          "tagName": "v1.8.4",
          "title": "Serial Tool v1.8.4 — 官方镜像自更新支持",
          "channel": "stable",
          "prerelease": false,
          "publishedAt": "2026-12-10T16:00:00Z",
          "releaseNotes": "## 新特性\n- 支持官方镜像与 GitHub 自由切换",
          "htmlUrl": "https://github.com/murakami-yu/Serial_Tool/releases/tag/v1.8.4",
          "packages": [
            {
              "rid": "win-x64",
              "assetName": "SerialTool.exe",
              "url": "./latest/SerialTool.exe",
              "sha256": "d942d9b9c57b0eb2a3be3c0fbdf007751d1b8497a6df04e7a2bdaae113e67595",
              "sizeBytes": 89351368,
              "selfContained": true
            }
          ]
        }
        """;

        var manifestUri = new Uri(UpdateSourceEndpoints.DefaultMirrorManifestUrl, UriKind.Absolute);
        Assert.True(MirrorManifestParser.TryParseManifestJson(json, manifestUri, Architecture.X64, out var c));
        Assert.NotNull(c);
        Assert.Equal(AppSemVer.Parse("1.8.4"), c!.Version);
        Assert.Equal("v1.8.4", c.TagName);
        Assert.Equal("SerialTool.exe", c.AssetName);
        Assert.Equal(89351368, c.AssetSize);
        Assert.Equal("https://app.cor2m4tes.com/serial-tool/latest/SerialTool.exe", c.DownloadUrl);
        Assert.Equal("d942d9b9c57b0eb2a3be3c0fbdf007751d1b8497a6df04e7a2bdaae113e67595", c.Sha256Hex);
        Assert.Equal(UpdateSourceEndpoints.MirrorSourceName, c.SourceName);
        Assert.False(c.IsPrerelease);

        // ARM64 兼容回退到 win-x64 单文件包
        Assert.True(MirrorManifestParser.TryParseManifestJson(json, manifestUri, Architecture.Arm64, out var arm));
        Assert.NotNull(arm);
        Assert.Equal("https://app.cor2m4tes.com/serial-tool/latest/SerialTool.exe", arm!.DownloadUrl);
    }

    [Theory]
    [InlineData("https://evil.example.com/SerialTool.exe", false)]
    [InlineData("http://app.cor2m4tes.com/serial-tool/latest/SerialTool.exe", false)]
    [InlineData("https://app.cor2m4tes.com/serial-tool/latest/SerialTool.exe", true)]
    public void MirrorManifestParser_EnforcesTrustedHttpsMirrorDomain(string pkgUrl, bool expectedOk)
    {
        var json = $$"""
        {
          "schemaVersion": 1,
          "version": "1.8.4",
          "packages": [
            {
              "rid": "win-x64",
              "assetName": "SerialTool.exe",
              "url": "{{pkgUrl}}",
              "sha256": "d942d9b9c57b0eb2a3be3c0fbdf007751d1b8497a6df04e7a2bdaae113e67595",
              "sizeBytes": 1024
            }
          ]
        }
        """;

        var manifestUri = new Uri(UpdateSourceEndpoints.DefaultMirrorManifestUrl, UriKind.Absolute);
        Assert.Equal(expectedOk, MirrorManifestParser.TryParseManifestJson(json, manifestUri, Architecture.X64, out _));
    }

    [Fact]
    public void MirrorManifestParser_AllowsLoopbackOnlyWhenEnabled()
    {
        const string json = """
        {
          "schemaVersion": 1,
          "version": "1.8.4",
          "packages": [
            {
              "rid": "win-x64",
              "assetName": "SerialTool.exe",
              "url": "./latest/SerialTool.exe",
              "sizeBytes": 4096
            }
          ]
        }
        """;

        var loopbackUri = new Uri("http://127.0.0.1:18080/serial-tool/manifest.json", UriKind.Absolute);
        Assert.False(MirrorManifestParser.TryParseManifestJson(json, loopbackUri, Architecture.X64, out _, allowLoopback: false));
        Assert.True(MirrorManifestParser.TryParseManifestJson(json, loopbackUri, Architecture.X64, out var c, allowLoopback: true));
        Assert.Equal("http://127.0.0.1:18080/serial-tool/latest/SerialTool.exe", c!.DownloadUrl);
    }

    [Fact]
    public void UpdatePlanResolver_AutoModeTieBreaking_PrefersEarlierMirrorCandidate()
    {
        var mirror = MakeCandidate("v1.8.4", prerelease: false) with
        {
            DownloadUrl = "https://app.cor2m4tes.com/serial-tool/latest/SerialTool.exe",
            SourceName = UpdateSourceEndpoints.MirrorSourceName,
        };
        var github = MakeCandidate("v1.8.4", prerelease: false) with
        {
            SourceName = UpdateSourceEndpoints.GitHubSourceName,
        };

        var chosen = UpdatePlanResolver.SelectAvailableUpdate(
            AppSemVer.Parse("1.8.3"),
            [mirror, github],
            includePrerelease: false);

        Assert.NotNull(chosen);
        Assert.Equal(UpdateSourceEndpoints.MirrorSourceName, chosen!.SourceName);
        Assert.StartsWith("https://app.cor2m4tes.com/", chosen.DownloadUrl, StringComparison.Ordinal);
    }

    private static ReleaseCandidate MakeCandidate(string tag, bool prerelease)
    {
        var ver = AppSemVer.Parse(tag);
        return new ReleaseCandidate
        {
            Version = ver,
            TagName = tag,
            Title = $"Serial Tool {tag}",
            ReleaseNotes = "notes",
            IsPrerelease = prerelease,
            HtmlUrl = $"https://github.com/murakami-yu/Serial_Tool/releases/tag/{tag}",
            AssetName = "SerialTool.exe",
            AssetSize = 76_000_000,
            DownloadUrl = $"https://github.com/murakami-yu/Serial_Tool/releases/download/{tag}/SerialTool.exe",
            Sha256Hex = "394a4a6480d7ee065f2359037fea0142f9d61f4be3f2a2afcb8b8dee38c2559d",
        };
    }
}
