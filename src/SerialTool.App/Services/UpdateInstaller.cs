using System.Buffers;
using System.Diagnostics;
using System.IO;
using System.Security.Cryptography;
using SerialTool.Core.Updating;

namespace SerialTool.App.Services;

/// <summary>
/// 单文件免安装版无黑框自替换与暂存校验工具：
/// 1. 优先在当前 exe 同目录建立隐藏 <c>.update_staging</c> 暂存区，保证同 NTFS 分区 O(1) 原子重命名；
/// 2. 只读目录（如 Program Files）自动回退至 <c>%LOCALAPPDATA%\SerialTool\Updates</c>；
/// 3. 利用 Windows NTFS 支持对运行中 .exe 执行同目录重命名（<c>File.Move(cur, cur + ".old")</c>）的特性，
///    零 .bat / 零命令行黑框完成原位更新并拉起新进程，下次启动后台静默清理 <c>.old</c> 旧文件。
/// </summary>
public static class UpdateInstaller
{
    public const string StagingFolderName = ".update_staging";

    /// <summary>检测当前是否从 VS / dotnet run 的 bin\Debug 或 bin\Release 编译输出目录运行。</summary>
    public static bool IsDevelopmentOutputRun(string? processPath = null)
    {
        var path = processPath ?? Environment.ProcessPath;
        if (string.IsNullOrWhiteSpace(path))
            return true;

        var normalized = path.Replace('/', '\\');
        return normalized.Contains(@"\bin\Debug\", StringComparison.OrdinalIgnoreCase)
            || normalized.Contains(@"\bin\Release\", StringComparison.OrdinalIgnoreCase);
    }

    public static string GetExecutableDirectory(string? processPath = null)
    {
        var exe = processPath ?? Environment.ProcessPath;
        if (!string.IsNullOrWhiteSpace(exe))
        {
            var dir = Path.GetDirectoryName(exe);
            if (!string.IsNullOrWhiteSpace(dir))
                return dir;
        }
        return AppContext.BaseDirectory.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
    }

    /// <summary>解析暂存目录并返回 exe 所在目录是否可直接写入。</summary>
    public static (string StagingDir, bool IsExeDirWritable) ResolveStagingDirectory(string? processPath = null)
    {
        var exeDir = GetExecutableDirectory(processPath);
        if (CanWriteToDirectory(exeDir))
        {
            var localStaging = Path.Combine(exeDir, StagingFolderName);
            EnsureStagingDirectory(localStaging, hideFolder: true);
            return (localStaging, true);
        }

        var fallback = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "SerialTool", "Updates");
        EnsureStagingDirectory(fallback, hideFolder: false);
        return (fallback, false);
    }

    public static string GetVerifiedCacheFilePath(string stagingDir, AppSemVer version)
        => Path.Combine(stagingDir, $"SerialTool_v{version.ToNormalizedString()}.verified.exe");

    public static string GetPartDownloadFilePath(string stagingDir, AppSemVer version)
        => Path.Combine(stagingDir, $"SerialTool_v{version.ToNormalizedString()}.{Environment.ProcessId}.part");

    /// <summary>校验已落盘文件的三重安全门禁（文件体积 + SHA-256 摘要 + Windows PE 可执行头）。</summary>
    public static async Task<(bool Ok, string? ErrorMessage)> VerifyStagedExecutableAsync(
        string filePath,
        long expectedSize,
        string? expectedSha256Hex,
        CancellationToken ct = default)
    {
        try
        {
            var fi = new FileInfo(filePath);
            if (!fi.Exists || fi.Length < 4096)
                return (false, "下载文件不存在或体积异常截断。");

            if (expectedSize > 0 && fi.Length != expectedSize)
                return (false, $"文件大小不匹配（预期 {expectedSize:N0} B，实际 {fi.Length:N0} B）。");

            await using var fs = new FileStream(
                filePath,
                FileMode.Open,
                FileAccess.Read,
                FileShare.Read,
                bufferSize: 65536,
                useAsync: true);

            // 门禁 3：先读前 4096 字节验证 Windows PE 头，秒级拦截 HTML 门户页
            var headerBuf = ArrayPool<byte>.Shared.Rent(4096);
            try
            {
                var headerRead = await ReadUpToAsync(fs, headerBuf.AsMemory(0, 4096), ct).ConfigureAwait(false);
                if (!UpdatePlanResolver.IsValidWindowsExecutableHeader(headerBuf.AsSpan(0, headerRead)))
                    return (false, "下载内容不是有效的 Windows 可执行程序（可能受到网络认证页劫持）。");
            }
            finally
            {
                ArrayPool<byte>.Shared.Return(headerBuf);
            }

            // 门禁 2：密码学 SHA-256 完整性复验
            if (!string.IsNullOrWhiteSpace(expectedSha256Hex))
            {
                fs.Position = 0;
                using var sha = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
                var buf = ArrayPool<byte>.Shared.Rent(65536);
                try
                {
                    int read;
                    while ((read = await fs.ReadAsync(buf.AsMemory(0, 65536), ct).ConfigureAwait(false)) > 0)
                    {
                        sha.AppendData(buf, 0, read);
                    }
                }
                finally
                {
                    ArrayPool<byte>.Shared.Return(buf);
                }

                Span<byte> hashBytes = stackalloc byte[32];
                sha.GetHashAndReset(hashBytes);
                var actualHex = Convert.ToHexStringLower(hashBytes);
                if (!string.Equals(actualHex, expectedSha256Hex.Trim(), StringComparison.OrdinalIgnoreCase))
                    return (false, "SHA-256 哈希校验未通过，安装包可能已损坏，请重新下载。");
            }

            return (true, null);
        }
        catch (OperationCanceledException)
        {
            throw;
        }
        catch (Exception ex)
        {
            return (false, $"校验安装包时发生异常：{ex.Message}");
        }
    }

    /// <summary>
    /// 在关闭主窗口前执行前置校验与只读目录兜底（此时不改名当前运行中的单文件 .exe，
    /// 确保后续 <c>MainWindow.Closed</c> / <c>Dispose</c> 阶段单文件压缩包内延迟加载程序集 100% 可读）。
    /// 返回 <c>ShouldScheduleExitSwap = true</c> 时，实际重命名与拉起新进程将在 <see cref="App"/> 退出末尾执行。
    /// </summary>
    public static (bool Ok, bool ShouldScheduleExitSwap, string? Message) PrepareUpdateForShutdown(
        string verifiedFilePath,
        ReleaseCandidate candidate,
        bool allowDevUpdate)
    {
        var currentExe = Environment.ProcessPath;
        if (string.IsNullOrWhiteSpace(currentExe) || !File.Exists(currentExe))
            return (false, false, "无法定位当前运行的可执行文件路径。");

        if (!File.Exists(verifiedFilePath))
            return (false, false, "未找到已校验的更新包，请重新点击下载更新。");

        try
        {
            Span<byte> hdr = stackalloc byte[512];
            using var hfs = new FileStream(verifiedFilePath, FileMode.Open, FileAccess.Read, FileShare.Read);
            var n = hfs.Read(hdr);
            if (!UpdatePlanResolver.IsValidWindowsExecutableHeader(hdr[..n]))
                return (false, false, "更新包可执行文件头校验失败，已中止替换。");
        }
        catch (Exception ex)
        {
            return (false, false, $"无法读取更新包：{ex.Message}");
        }

        if (!allowDevUpdate && IsDevelopmentOutputRun(currentExe))
        {
            return (false, false,
                "当前处于开发编译目录（bin/Debug 或 bin/Release），已跳过覆盖本地开发产物；正式发布单文件版将执行原位替换重启。");
        }

        var exeDir = GetExecutableDirectory(currentExe);
        var targetFileName = UpdatePlanResolver.ResolveTargetExecutableFileName(
            currentExe, candidate.AssetName, candidate.Version);

        if (!CanWriteToDirectory(exeDir))
        {
            try
            {
                var fallbackDir = Path.GetDirectoryName(verifiedFilePath) ?? Path.GetTempPath();
                var friendlyCopy = Path.Combine(fallbackDir, targetFileName);
                if (!string.Equals(verifiedFilePath, friendlyCopy, StringComparison.OrdinalIgnoreCase))
                    File.Copy(verifiedFilePath, friendlyCopy, overwrite: true);

                Process.Start(new ProcessStartInfo("explorer.exe", $"/select,\"{friendlyCopy}\"")
                {
                    UseShellExecute = true,
                });
                return (true, false, $"当前程序目录受系统权限保护，已为您在下载目录准备好新版 {targetFileName} 并定位打开。");
            }
            catch (Exception ex)
            {
                return (false, false, $"当前程序目录只读且无法打开下载目录：{ex.Message}");
            }
        }

        return (true, true, null);
    }

    /// <summary>
    /// 在 <c>App.Exit</c> 完成全部窗口释放与配置刷盘后执行的最终步骤：
    /// 此时不再触发任何延迟业务程序集加载，安全重命名当前单文件 .exe 为 .old、移入新版并无黑框拉起新进程。
    /// </summary>
    public static void ExecuteExitSwapAndLaunch(
        string verifiedFilePath,
        ReleaseCandidate candidate,
        AppSemVer currentVersion)
    {
        var currentExe = Environment.ProcessPath;
        if (string.IsNullOrWhiteSpace(currentExe) || !File.Exists(currentExe) || !File.Exists(verifiedFilePath))
            return;

        var exeDir = GetExecutableDirectory(currentExe);
        var targetFileName = UpdatePlanResolver.ResolveTargetExecutableFileName(
            currentExe, candidate.AssetName, candidate.Version);
        var targetExePath = Path.Combine(exeDir, targetFileName);
        var oldBackupPath = currentExe + ".old";

        if (File.Exists(oldBackupPath))
        {
            try
            {
                File.Delete(oldBackupPath);
            }
            catch
            {
                oldBackupPath = $"{currentExe}.{Environment.ProcessId}.old";
            }
        }

        var movedCurrentToOld = false;
        try
        {
            File.Move(currentExe, oldBackupPath, overwrite: true);
            movedCurrentToOld = true;

            File.Move(verifiedFilePath, targetExePath, overwrite: true);

            var psi = new ProcessStartInfo(targetExePath)
            {
                UseShellExecute = false,
                WorkingDirectory = exeDir,
            };
            psi.ArgumentList.Add("--wait-pid");
            psi.ArgumentList.Add(Environment.ProcessId.ToString());
            psi.ArgumentList.Add("--cleanup-old");
            psi.ArgumentList.Add(oldBackupPath);
            psi.ArgumentList.Add("--updated-from");
            psi.ArgumentList.Add(currentVersion.ToNormalizedString());

            var started = Process.Start(psi);
            if (started is null)
                throw new InvalidOperationException("操作系统未能创建新版进程实例。");

            AppLog.Info($"[自更新] 原子替换成功，已拉起新版 PID={started.Id}: {targetExePath}");
        }
        catch (Exception ex)
        {
            AppLog.Error("[自更新] 退出期原子替换或启动新版失败，正在执行原子回滚", ex);
            if (movedCurrentToOld)
            {
                try
                {
                    if (!File.Exists(currentExe) && File.Exists(oldBackupPath))
                        File.Move(oldBackupPath, currentExe, overwrite: true);
                }
                catch (Exception rollbackEx)
                {
                    AppLog.Error("[自更新] 回滚原可执行文件失败", rollbackEx);
                }
            }
        }
    }

    /// <summary>
    /// 在 <see cref="App.OnStartup"/> 启动早期调用：记录升级完成日志，并在后台线程延迟清理旧版 <c>.old</c> 与过期暂存包。
    /// </summary>
    public static void HandleStartupCleanup(string[] args, AppSemVer currentVersion)
    {
        int waitPid = 0;
        string? explicitOldPath = null;
        string? updatedFrom = null;

        for (var i = 0; i < args.Length; i++)
        {
            if (string.Equals(args[i], "--wait-pid", StringComparison.OrdinalIgnoreCase) && i + 1 < args.Length)
                _ = int.TryParse(args[++i], out waitPid);
            else if (string.Equals(args[i], "--cleanup-old", StringComparison.OrdinalIgnoreCase) && i + 1 < args.Length)
                explicitOldPath = args[++i];
            else if (string.Equals(args[i], "--updated-from", StringComparison.OrdinalIgnoreCase) && i + 1 < args.Length)
                updatedFrom = args[++i];
        }

        if (!string.IsNullOrWhiteSpace(updatedFrom))
            AppLog.Info($"[自更新] 已从 v{updatedFrom} 成功升级至 v{currentVersion.ToNormalizedString()}");

        _ = Task.Run(async () =>
        {
            try
            {
                if (waitPid > 0)
                {
                    try
                    {
                        using var oldProc = Process.GetProcessById(waitPid);
                        oldProc.WaitForExit(10_000);
                    }
                    catch
                    {
                        // 旧进程已退出
                    }
                }

                // 1. 优先等待旧进程释放映像句柄并清理指定的 --cleanup-old 文件
                if (!string.IsNullOrWhiteSpace(explicitOldPath))
                {
                    for (var attempt = 0; attempt < 20; attempt++)
                    {
                        if (!File.Exists(explicitOldPath))
                            break;
                        try
                        {
                            File.Delete(explicitOldPath);
                            AppLog.Info($"[自更新] 已静默清理旧版可执行文件: {Path.GetFileName(explicitOldPath)}");
                            break;
                        }
                        catch
                        {
                            await Task.Delay(250).ConfigureAwait(false);
                        }
                    }
                }
                else
                {
                    await Task.Delay(1200).ConfigureAwait(false);
                }

                // 2. 顺带清理同目录历史遗留的 *.exe.old / *.old 备份与已过期的暂存包
                var exeDir = GetExecutableDirectory();
                if (!IsDevelopmentOutputRun() && Directory.Exists(exeDir))
                {
                    foreach (var oldFile in Directory.EnumerateFiles(exeDir, "*.exe*.old"))
                    {
                        try { File.Delete(oldFile); } catch { }
                    }

                    var staging = Path.Combine(exeDir, StagingFolderName);
                    CleanupObsoleteStagingFiles(staging, currentVersion);
                }
            }
            catch
            {
                // 后台清理静默容错，绝不影响主进程运行
            }
        });
    }

    private static void CleanupObsoleteStagingFiles(string stagingDir, AppSemVer currentVersion)
    {
        if (!Directory.Exists(stagingDir))
            return;

        try
        {
            foreach (var file in Directory.EnumerateFiles(stagingDir))
            {
                var name = Path.GetFileName(file);
                // 清理上次中断遗留的 .part 临时文件
                if (name.EndsWith(".part", StringComparison.OrdinalIgnoreCase))
                {
                    try
                    {
                        if ((DateTime.UtcNow - File.GetLastWriteTimeUtc(file)).TotalHours >= 1)
                            File.Delete(file);
                    }
                    catch { }
                    continue;
                }

                // 清理版本号 <= 当前已运行版本的旧 .verified.exe 包
                if (name.StartsWith("SerialTool_v", StringComparison.OrdinalIgnoreCase)
                    && name.EndsWith(".verified.exe", StringComparison.OrdinalIgnoreCase))
                {
                    var verSlice = name["SerialTool_v".Length..^".verified.exe".Length];
                    if (AppSemVer.TryParse(verSlice, out var stagedVer) && stagedVer <= currentVersion)
                    {
                        try { File.Delete(file); } catch { }
                    }
                }
            }

            if (!Directory.EnumerateFileSystemEntries(stagingDir).Any())
            {
                try { Directory.Delete(stagingDir, recursive: false); } catch { }
            }
        }
        catch { }
    }

    public static bool CanWriteToDirectory(string dir)
    {
        try
        {
            if (!Directory.Exists(dir))
                return false;
            var probe = Path.Combine(dir, $".upd_probe_{Environment.ProcessId}_{Guid.NewGuid():N}");
            File.WriteAllBytes(probe, []);
            File.Delete(probe);
            return true;
        }
        catch
        {
            return false;
        }
    }

    private static void EnsureStagingDirectory(string dir, bool hideFolder)
    {
        try
        {
            var di = Directory.CreateDirectory(dir);
            if (hideFolder && (di.Attributes & FileAttributes.Hidden) == 0)
            {
                di.Attributes |= FileAttributes.Hidden;
            }
        }
        catch { }
    }

    private static async Task<int> ReadUpToAsync(Stream stream, Memory<byte> buffer, CancellationToken ct)
    {
        var total = 0;
        while (total < buffer.Length)
        {
            var n = await stream.ReadAsync(buffer[total..], ct).ConfigureAwait(false);
            if (n == 0)
                break;
            total += n;
        }
        return total;
    }
}
