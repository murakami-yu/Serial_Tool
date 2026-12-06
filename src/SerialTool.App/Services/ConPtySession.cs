using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace SerialTool.App.Services;

/// <summary>
/// ConPTY 本地终端会话（Win10 1809+ 系统 API，P/Invoke 零外部依赖）：
/// 承载 pwsh / powershell / cmd，实现 IBusBackend 事件流，终端视图直接复用。
/// 关闭顺序：先关输入管写端（EOF → shell 退出）→ 等待进程 → 兜底 Terminate →
/// CancelSynchronousIo 取消读线程阻塞读 → 收 ConPTY（Win10 死锁规避，详见 Teardown）。
/// 整套拆卸在线程池执行（Close/Dispose = Task.Run），UI 线程绝不承担。
/// </summary>
public sealed class ConPtySession : SerialTool.Backends.IBusBackend
{
    // ---------- Win32 interop ----------

    [StructLayout(LayoutKind.Sequential)]
    private struct COORD { public short X, Y; }

    [StructLayout(LayoutKind.Sequential)]
    private struct SECURITY_ATTRIBUTES { public int nLength; public IntPtr lpSecurityDescriptor; public bool bInheritHandle; }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct STARTUPINFO
    {
        public int cb;
        public IntPtr lpReserved, lpDesktop, lpTitle;
        // 注意：8 个 DWORD（含易漏的 dwXSize/dwYSize）——少 2 个会使 STARTUPINFOEXW 尺寸 104≠112，
        // cb 低于最低值 → CreateProcessW 报 87（参数无效）
        public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
        public short wShowWindow, cbReserved2;
        public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct STARTUPINFOEX
    {
        public STARTUPINFO StartupInfo;
        public IntPtr lpAttributeList;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PROCESS_INFORMATION
    {
        public IntPtr hProcess, hThread;
        public int dwProcessId, dwThreadId;
    }

    private const uint EXTENDED_STARTUPINFO_PRESENT = 0x00080000;
    private const int STARTF_USESTDHANDLES = 0x00000100;
    private const uint PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE = 0x00020016;

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CreatePipe(out IntPtr hReadPipe, out IntPtr hWritePipe,
        ref SECURITY_ATTRIBUTES lpPipeAttributes, uint nSize);

    [DllImport("kernel32.dll", SetLastError = false)]
    private static extern int CreatePseudoConsole(COORD size, IntPtr hInput, IntPtr hOutput,
        uint dwFlags, out IntPtr phPC);

    [DllImport("kernel32.dll", SetLastError = false)]
    private static extern int ResizePseudoConsole(IntPtr hPC, COORD size);

    [DllImport("kernel32.dll", SetLastError = false)]
    private static extern void ClosePseudoConsole(IntPtr hPC);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool InitializeProcThreadAttributeList(IntPtr lpAttributeList,
        int dwAttributeCount, int dwFlags, ref IntPtr lpSize);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool UpdateProcThreadAttribute(IntPtr lpAttributeList, uint dwFlags,
        IntPtr attribute, IntPtr lpValue, IntPtr cbSize, IntPtr lpPreviousValue, IntPtr lpReturnSize);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern void DeleteProcThreadAttributeList(IntPtr lpAttributeList);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr GetProcessHeap();

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr HeapAlloc(IntPtr hHeap, uint dwFlags, IntPtr dwBytes);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool HeapFree(IntPtr hHeap, uint dwFlags, IntPtr lpMem);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern bool CreateProcessW(string? lpApplicationName, System.Text.StringBuilder lpCommandLine,
        IntPtr lpProcessAttributes, IntPtr lpThreadAttributes, bool bInheritHandles, uint dwCreationFlags,
        IntPtr lpEnvironment, string? lpCurrentDirectory, ref STARTUPINFOEX lpStartupInfo,
        out PROCESS_INFORMATION lpProcessInformation);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool ReadFile(IntPtr hFile, byte[] lpBuffer, uint nNumberOfBytesToRead,
        out uint lpNumberOfBytesRead, IntPtr lpOverlapped);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool WriteFile(IntPtr hFile, in byte lpBuffer, uint nNumberOfBytesToWrite,
        out uint lpNumberOfBytesWritten, IntPtr lpOverlapped);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint WaitForSingleObject(IntPtr hHandle, uint dwMilliseconds);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool TerminateProcess(IntPtr hProcess, uint uExitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr hObject);

    // Win10 关窗死锁规避三件套：CancelSynchronousIo 解除读线程的阻塞 ReadFile（ClosePseudoConsole 的前置条件）
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CancelSynchronousIo(IntPtr hThread);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr OpenThread(uint dwDesiredAccess, bool bInheritHandle, uint dwThreadId);

    [DllImport("kernel32.dll")]
    private static extern uint GetCurrentThreadId();

    // ---------- 会话实现 ----------

    private sealed class UnownedProcessWaitHandle : WaitHandle
    {
        public UnownedProcessWaitHandle(IntPtr processHandle)
        {
            SafeWaitHandle = new SafeWaitHandle(processHandle, ownsHandle: false);
        }
    }

    private readonly object _teardownSync = new();
    private IntPtr _hPC, _hInWrite, _hOutRead, _hProc, _hThread, _attrList, _heap;
    private Thread? _readThread;
    private System.Threading.Tasks.Task? _teardownTask;
    private UnownedProcessWaitHandle? _procWaitHandle;
    private RegisteredWaitHandle? _exitWaitRegistration;
    private uint _readTid;              // 读线程 TID（Teardown 里 CancelSynchronousIo 用）
    private volatile bool _running;
    private int _tornDown;              // Close/Dispose 双调用只生效一次
    private int _immediateExit;         // 应用关窗退出态：缩短等待立即回收，避免卡入 LdrShutdownProcess Loader Lock
    private int _exitNotified;          // 进程退出 / 读管 EOF 仅触发一次 ErrorOccurred

    private const uint INFINITE = 0xFFFFFFFF;

    public string Name => "Local";
    public bool IsOpen => _running;
    public string CommandLine { get; }
    public int ProcessId { get; }

    public event EventHandler<SerialTool.Backends.TimedData>? DataReceived;
    public event EventHandler<string>? ErrorOccurred;

    public System.Collections.Generic.IReadOnlyList<SerialTool.Backends.DeviceInfo> Scan()
        => Array.Empty<SerialTool.Backends.DeviceInfo>();

    /// <summary>按优先级选择 shell：PowerShell 7 → Windows PowerShell → cmd。</summary>
    public static string PreferredShell() =>
        File.Exists(Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "PowerShell", "7", "pwsh.exe"))
            ? "pwsh.exe -NoLogo"
            : "powershell.exe -NoLogo";

    public ConPtySession(int cols, int rows, string? workingDirectory = null)
        : this(PreferredShell(), cols, rows, workingDirectory)
    {
    }

    public ConPtySession(string commandLine, int cols, int rows, string? workingDirectory = null)
    {
        if (string.IsNullOrWhiteSpace(commandLine))
            throw new ArgumentException("本地终端命令行不能为空", nameof(commandLine));

        CommandLine = commandLine;
        var size = new COORD { X = (short)Math.Max(10, cols), Y = (short)Math.Max(2, rows) };

        var sa = new SECURITY_ATTRIBUTES { nLength = Marshal.SizeOf<SECURITY_ATTRIBUTES>() };
        if (!CreatePipe(out var inRead, out _hInWrite, ref sa, 0))
            throw new InvalidOperationException("ConPTY 输入管道创建失败");
        if (!CreatePipe(out _hOutRead, out var outWrite, ref sa, 0))
        {
            CloseAndZero(ref inRead);
            CloseAndZero(ref _hInWrite);
            throw new InvalidOperationException("ConPTY 输出管道创建失败");
        }

        var hr = CreatePseudoConsole(size, inRead, outWrite, 0, out _hPC);
        // 微软官方 ConPTY 规范：CreatePseudoConsole 已向 conhost 复制句柄，父进程须立即关闭副本以确保管道 EOF 正常传递
        CloseAndZero(ref inRead);
        CloseAndZero(ref outWrite);
        if (hr != 0)
        {
            CloseAndZero(ref _hInWrite);
            CloseAndZero(ref _hOutRead);
            throw new InvalidOperationException($"CreatePseudoConsole 失败 (hr=0x{hr:X8})——需要 Windows 10 1809+");
        }

        try
        {
            var attrSize = IntPtr.Zero;
            InitializeProcThreadAttributeList(IntPtr.Zero, 1, 0, ref attrSize); // 预期失败并回填所需尺寸
            if (attrSize == IntPtr.Zero)
                throw new InvalidOperationException("属性列表尺寸查询失败");
            _heap = GetProcessHeap();
            _attrList = HeapAlloc(_heap, 0, attrSize);
            if (_attrList == IntPtr.Zero ||
                !InitializeProcThreadAttributeList(_attrList, 1, 0, ref attrSize))
                throw new InvalidOperationException("属性列表初始化失败");

            if (!UpdateProcThreadAttribute(_attrList, 0,
                    (IntPtr)PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, _hPC, (IntPtr)IntPtr.Size,
                    IntPtr.Zero, IntPtr.Zero))
                throw new InvalidOperationException("伪控制台属性设置失败");

            var resolvedWorkDir = !string.IsNullOrWhiteSpace(workingDirectory)
                ? workingDirectory
                : Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            if (string.IsNullOrWhiteSpace(resolvedWorkDir) || !Directory.Exists(resolvedWorkDir))
                resolvedWorkDir = null;

            var si = new STARTUPINFOEX { StartupInfo = { cb = Marshal.SizeOf<STARTUPINFOEX>() } };
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES; // 与 Pty.Net 一致：禁止子进程回落到父控制台
            si.lpAttributeList = _attrList; // 属性列表必须经本结构体带给 CreateProcessW（空则报 87）
            if (!CreateProcessW(null, new System.Text.StringBuilder(commandLine),
                    IntPtr.Zero, IntPtr.Zero, false, EXTENDED_STARTUPINFO_PRESENT,
                    IntPtr.Zero, resolvedWorkDir, ref si, out var pi))
            {
                var err = Marshal.GetLastWin32Error();
                throw new InvalidOperationException($"启动进程失败（{commandLine}，Win32 错误 {err}）");
            }
            _hProc = pi.hProcess;
            _hThread = pi.hThread;
            ProcessId = pi.dwProcessId;
        }
        catch
        {
            TeardownHandles();
            throw;
        }

        _running = true;
        _readThread = new Thread(ReadLoop) { IsBackground = true, Name = "ConPtyRead" };
        _readThread.Start();

        // ConPTY 的 conhost.exe 在子 shell（pwsh/powershell/cmd）退出后仍会保活直至 ClosePseudoConsole，
        // 单靠 ReadFile EOF 无法感知 shell 退出；注册内核等待池监听子进程句柄，零专用线程栈开销
        _procWaitHandle = new UnownedProcessWaitHandle(_hProc);
        _exitWaitRegistration = ThreadPool.RegisterWaitForSingleObject(
            _procWaitHandle,
            OnProcessExited,
            state: null,
            millisecondsTimeOutInterval: -1,
            executeOnlyOnce: true);
    }

    private void OnProcessExited(object? state, bool timedOut)
    {
        if (timedOut || !_running || Volatile.Read(ref _tornDown) != 0) return;
        _ = System.Threading.Tasks.Task.Run(async () =>
        {
            try
            {
                // 给 ReadLoop 留出短暂窗口排空最后一批输出（如退出前打印的末尾行）
                await System.Threading.Tasks.Task.Delay(60).ConfigureAwait(false);
                if (!_running || Volatile.Read(ref _tornDown) != 0) return;
                NotifyNaturalExit();
                await EnsureTeardownTask(immediateTerminate: false).ConfigureAwait(false);
            }
            catch
            {
                // 进程句柄已被销毁时安全忽略
            }
        });
    }

    private void NotifyNaturalExit()
    {
        _running = false;
        if (Interlocked.Exchange(ref _exitNotified, 1) == 0)
            ErrorOccurred?.Invoke(this, "本地终端已退出");
    }

    /// <summary>终端网格尺寸变化 → ConPTY resize。</summary>
    public void Resize(int cols, int rows)
    {
        if (!_running || _hPC == IntPtr.Zero) return;
        ResizePseudoConsole(_hPC, new COORD { X = (short)Math.Max(10, cols), Y = (short)Math.Max(2, rows) });
    }

    public void Write(ReadOnlySpan<byte> data)
    {
        if (!_running) throw new InvalidOperationException("本地终端已关闭");
        if (data.IsEmpty) return;
        var rem = data;
        while (!rem.IsEmpty)
        {
            if (!WriteFile(_hInWrite, in MemoryMarshal.GetReference(rem), (uint)rem.Length, out var written, IntPtr.Zero)
                || written == 0)
                throw new InvalidOperationException("写入本地终端失败");
            rem = rem[(int)written..];
        }
    }

    /// <summary>关闭/释放：整套拆卸卸载到线程池——Win10 上 ClosePseudoConsole 存在死锁风险
    ///（见 TeardownCore 注释），绝不能让调用线程（关窗场景 = UI 线程）在无 CancelSynchronousIo 时阻塞。</summary>
    public void Close() => _ = EnsureTeardownTask(immediateTerminate: false);

    public void Dispose() => _ = EnsureTeardownTask(immediateTerminate: false);

    /// <summary>应用关窗退出专用：快速终止子进程并在后台完成 ClosePseudoConsole，供宿主在退出前有界等待，
    /// 彻底杜绝进入 Win32 LdrShutdownProcess（持有 Loader Lock）后后台线程调用 ClosePseudoConsole 引发僵尸进程死锁。</summary>
    public System.Threading.Tasks.Task DisposeForExitAsync() => EnsureTeardownTask(immediateTerminate: true);

    private System.Threading.Tasks.Task EnsureTeardownTask(bool immediateTerminate)
    {
        if (immediateTerminate)
            Volatile.Write(ref _immediateExit, 1);

        lock (_teardownSync)
        {
            _teardownTask ??= System.Threading.Tasks.Task.Run(() => TeardownCore(Volatile.Read(ref _immediateExit) != 0));
            return _teardownTask;
        }
    }

    private void ReadLoop()
    {
        _readTid = GetCurrentThreadId();   // 供 Teardown 取消阻塞读
        var buf = new byte[8192];
        var notifyExit = false;
        while (_running)
        {
            try
            {
                if (!ReadFile(_hOutRead, buf, (uint)buf.Length, out var n, IntPtr.Zero) || n == 0)
                {
                    notifyExit = _running; // 仅非主动 Teardown 时的自然 EOF/退出才通知上层
                    break;
                }
                var data = new byte[n];
                Array.Copy(buf, data, n);
                DataReceived?.Invoke(this, new SerialTool.Backends.TimedData(DateTime.Now, data));
            }
            catch (Exception)
            {
                notifyExit = _running;
                break;
            }
        }
        _running = false;
        if (notifyExit)
            NotifyNaturalExit();
    }

    private void TeardownCore(bool immediateTerminate)
    {
        // Close + Dispose 会接连入队两次，只生效一次
        if (Interlocked.Exchange(ref _tornDown, 1) == 1) return;
        _running = false;

        _exitWaitRegistration?.Unregister(null);
        _exitWaitRegistration = null;
        _procWaitHandle?.Dispose();
        _procWaitHandle = null;

        CloseAndZero(ref _hInWrite); // EOF → ConPTY 通知子 shell 退出
        if (_hProc != IntPtr.Zero)
        {
            var fastExit = immediateTerminate || Volatile.Read(ref _immediateExit) != 0;
            var waitMs = fastExit ? 40u : 250u;
            if (WaitForSingleObject(_hProc, waitMs) != 0)
            {
                TerminateProcess(_hProc, 0);
                WaitForSingleObject(_hProc, 80u);
            }
        }
        // Win10 死锁规避（Win11 已修复，本机不复现）：
        // ClosePseudoConsole 会等管道 I/O 退出，而读线程此时仍阻塞在输出管道的同步 ReadFile 上
        // → ClosePseudoConsole 永不返回 → UI 卡死（2026-09-21 Win10 复现机挂起 dump 实锤路径）。
        // 正解：先 CancelSynchronousIo 取消读线程的阻塞读（ReadFile 立即出错返回 → 读线程退出），再关。
        if (_readTid != 0 && _readThread?.IsAlive == true)
        {
            var hT = OpenThread(0x0001 /*THREAD_TERMINATE*/, false, _readTid);
            if (hT != IntPtr.Zero)
            {
                CancelSynchronousIo(hT);
                CloseHandle(hT);
            }
        }
        _readThread?.Join(immediateTerminate ? 200 : 350);
        if (_hPC != IntPtr.Zero)
        {
            var hpc = _hPC;
            _hPC = IntPtr.Zero;
            ClosePseudoConsole(hpc);
        }

        TeardownHandles();
    }

    private void TeardownHandles()
    {
        CloseAndZero(ref _hInWrite);
        if (_hPC != IntPtr.Zero)
        {
            var hpc = _hPC;
            _hPC = IntPtr.Zero;
            ClosePseudoConsole(hpc);
        }
        CloseAndZero(ref _hOutRead);
        CloseAndZero(ref _hProc);
        CloseAndZero(ref _hThread);
        if (_attrList != IntPtr.Zero)
        {
            var al = _attrList;
            _attrList = IntPtr.Zero;
            DeleteProcThreadAttributeList(al);
            if (_heap != IntPtr.Zero) HeapFree(_heap, 0, al);
        }
    }

    private static void CloseAndZero(ref IntPtr handle)
    {
        var h = handle;
        if (h != IntPtr.Zero)
        {
            handle = IntPtr.Zero;
            CloseHandle(h);
        }
    }
}
