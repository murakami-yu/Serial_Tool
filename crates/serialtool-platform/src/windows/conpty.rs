//! Win32 ConPTY session (`CreatePseudoConsole` + `CancelSynchronousIo` Win10 deadlock avoidance
//! + child process natural exit watcher + application exit Loader Lock guard).
//!
//! Direct Rust port of `src/SerialTool.App/Services/ConPtySession.cs`.

use std::ffi::c_void;
use std::io;
use std::mem::{size_of, zeroed};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use bytes::Bytes;
use crossbeam_channel::Sender;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole,
};
use windows::Win32::System::IO::CancelSynchronousIo;
use windows::Win32::System::Memory::{GetProcessHeap, HeapAlloc, HeapFree, HEAP_FLAGS};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    GetCurrentThreadId, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    OpenThread, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, STARTF_USESTDHANDLES,
    STARTUPINFOEXW, THREAD_TERMINATE, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject,
};
use windows::core::{PCWSTR, PWSTR};

/// Events emitted by a running [`ConPtySession`].
#[derive(Debug, Clone)]
pub enum ConPtyEvent {
    Data(Bytes),
    Exited(String),
}

/// Detect preferred interactive Windows shell: PowerShell 7 -> Windows PowerShell -> cmd.
#[must_use]
pub fn preferred_shell_command() -> String {
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        let pwsh = Path::new(&pf).join("PowerShell").join("7").join("pwsh.exe");
        if pwsh.is_file() {
            return format!("\"{}\" -NoLogo", pwsh.display());
        }
    }
    "powershell.exe -NoLogo".to_string()
}

struct HandleSlot {
    hpc: usize,
    in_write: usize,
    out_read: usize,
    proc: usize,
    thread: usize,
    attr_list: usize,
    heap: usize,
    read_handle: Option<JoinHandle<()>>,
    wait_handle: Option<JoinHandle<()>>,
}

struct SharedState {
    handles: Mutex<HandleSlot>,
    running: AtomicBool,
    torn_down: AtomicBool,
    exit_notified: AtomicBool,
    read_tid: AtomicU32,
    teardown_done: Mutex<bool>,
    teardown_cv: Condvar,
}

impl SharedState {
    fn notify_exit_once(&self, tx: &Sender<ConPtyEvent>, reason: &str) {
        self.running.store(false, Ordering::SeqCst);
        if !self.exit_notified.swap(true, Ordering::SeqCst) {
            let _ = tx.try_send(ConPtyEvent::Exited(reason.to_string()));
        }
    }
}

/// Live Windows ConPTY session with deterministic Win10/Win11 teardown.
pub struct ConPtySession {
    shared: Arc<SharedState>,
    write_lock: Mutex<()>,
    pub command_line: String,
    pub pid: u32,
}

impl ConPtySession {
    /// Spawn a new ConPTY child shell (e.g. `powershell.exe -NoLogo` or `cmd.exe`).
    pub fn spawn(
        command_line: impl Into<String>,
        cols: u16,
        rows: u16,
        working_dir: Option<&Path>,
        events: Sender<ConPtyEvent>,
    ) -> io::Result<Self> {
        Self::spawn_with_wakeup(command_line, cols, rows, working_dir, events, None)
    }

    /// Spawn a new ConPTY child shell with an optional reactive UI wakeup callback.
    pub fn spawn_with_wakeup(
        command_line: impl Into<String>,
        cols: u16,
        rows: u16,
        working_dir: Option<&Path>,
        events: Sender<ConPtyEvent>,
        on_wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> io::Result<Self> {
        let command_line = command_line.into();
        if command_line.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "ConPTY command line cannot be empty",
            ));
        }

        let size = COORD {
            X: cols.max(10) as i16,
            Y: rows.max(2) as i16,
        };

        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: false.into(),
        };

        let mut in_read = HANDLE::default();
        let mut in_write = HANDLE::default();
        let mut out_read = HANDLE::default();
        let mut out_write = HANDLE::default();

        unsafe {
            CreatePipe(&raw mut in_read, &raw mut in_write, Some(&sa), 0)
                .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;
            if let Err(e) = CreatePipe(&raw mut out_read, &raw mut out_write, Some(&sa), 0) {
                let _ = CloseHandle(in_read);
                let _ = CloseHandle(in_write);
                return Err(io::Error::from_raw_os_error(e.code().0));
            }
        }

        let hpc = match unsafe { CreatePseudoConsole(size, in_read, out_write, 0) } {
            Ok(h) => h,
            Err(e) => {
                unsafe {
                    let _ = CloseHandle(in_read);
                    let _ = CloseHandle(in_write);
                    let _ = CloseHandle(out_read);
                    let _ = CloseHandle(out_write);
                }
                return Err(io::Error::from_raw_os_error(e.code().0));
            }
        };

        // Per Microsoft ConPTY spec: close parent copies of conhost ends immediately so EOF propagates.
        unsafe {
            let _ = CloseHandle(in_read);
            let _ = CloseHandle(out_write);
        }

        // Build STARTUPINFOEXW with PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE
        let mut attr_size: usize = 0;
        unsafe {
            let _ = InitializeProcThreadAttributeList(None, 1, Some(0), &raw mut attr_size);
        }
        if attr_size == 0 {
            unsafe {
                ClosePseudoConsole(hpc);
                let _ = CloseHandle(in_write);
                let _ = CloseHandle(out_read);
            }
            return Err(io::Error::other("InitializeProcThreadAttributeList size == 0"));
        }

        let heap = unsafe { GetProcessHeap() }
            .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;
        let attr_mem = unsafe { HeapAlloc(heap, HEAP_FLAGS(0), attr_size) };
        if attr_mem.is_null() {
            unsafe {
                ClosePseudoConsole(hpc);
                let _ = CloseHandle(in_write);
                let _ = CloseHandle(out_read);
            }
            return Err(io::Error::other("HeapAlloc failed for proc thread attribute list"));
        }
        let attr_list = LPPROC_THREAD_ATTRIBUTE_LIST(attr_mem);

        let setup_res: io::Result<PROCESS_INFORMATION> = (|| unsafe {
            InitializeProcThreadAttributeList(Some(attr_list), 1, Some(0), &raw mut attr_size)
                .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;

            UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                Some(hpc.0 as *const c_void),
                size_of::<HPCON>(),
                None,
                None,
            )
            .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;

            let mut si: STARTUPINFOEXW = zeroed();
            si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            si.lpAttributeList = attr_list;

            let mut cmd_w: Vec<u16> = command_line.encode_utf16().chain(Some(0)).collect();
            let default_profile = std::env::var_os("USERPROFILE")
                .map(std::path::PathBuf::from)
                .filter(|p| p.is_dir());
            let effective_dir = working_dir
                .filter(|p| p.is_dir())
                .or(default_profile.as_deref());
            let work_dir_w: Option<Vec<u16>> = effective_dir
                .map(|p| p.as_os_str().to_string_lossy().encode_utf16().chain(Some(0)).collect());

            let mut pi: PROCESS_INFORMATION = zeroed();
            CreateProcessW(
                PCWSTR::null(),
                Some(PWSTR(cmd_w.as_mut_ptr())),
                None,
                None,
                false,
                EXTENDED_STARTUPINFO_PRESENT,
                None,
                work_dir_w
                    .as_ref()
                    .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
                &raw const si.StartupInfo,
                &raw mut pi,
            )
            .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;
            Ok(pi)
        })();

        let pi = match setup_res {
            Ok(pi) => pi,
            Err(err) => {
                unsafe {
                    DeleteProcThreadAttributeList(attr_list);
                    let _ = HeapFree(heap, HEAP_FLAGS(0), Some(attr_mem));
                    ClosePseudoConsole(hpc);
                    let _ = CloseHandle(in_write);
                    let _ = CloseHandle(out_read);
                }
                return Err(err);
            }
        };

        let shared = Arc::new(SharedState {
            handles: Mutex::new(HandleSlot {
                hpc: hpc.0 as usize,
                in_write: in_write.0 as usize,
                out_read: out_read.0 as usize,
                proc: pi.hProcess.0 as usize,
                thread: pi.hThread.0 as usize,
                attr_list: attr_mem as usize,
                heap: heap.0 as usize,
                read_handle: None,
                wait_handle: None,
            }),
            running: AtomicBool::new(true),
            torn_down: AtomicBool::new(false),
            exit_notified: AtomicBool::new(false),
            read_tid: AtomicU32::new(0),
            teardown_done: Mutex::new(false),
            teardown_cv: Condvar::new(),
        });

        // Reader thread
        let reader_shared = Arc::clone(&shared);
        let reader_events = events.clone();
        let reader_wakeup = on_wakeup.clone();
        let out_read_raw = out_read.0 as usize;
        let read_handle = thread::Builder::new()
            .name("ConPtyRead".into())
            .spawn(move || {
                reader_shared
                    .read_tid
                    .store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
                let mut buf = [0u8; 8192];
                let h = HANDLE(out_read_raw as *mut c_void);
                let mut natural_eof = false;

                while reader_shared.running.load(Ordering::Acquire) {
                    let mut n = 0u32;
                    let ok = unsafe { ReadFile(h, Some(&mut buf), Some(&raw mut n), None) };
                    if ok.is_err() || n == 0 {
                        natural_eof = reader_shared.running.load(Ordering::Acquire);
                        break;
                    }
                    let chunk = Bytes::copy_from_slice(&buf[..n as usize]);
                    let _ = reader_events.try_send(ConPtyEvent::Data(chunk));
                    if let Some(ref cb) = reader_wakeup {
                        cb();
                    }
                }

                if natural_eof {
                    reader_shared.notify_exit_once(&reader_events, "本地终端已退出");
                    if let Some(ref cb) = reader_wakeup {
                        cb();
                    }
                }
            })?;

        // Child process exit watcher: conhost keeps output pipe alive after child shell `exit`
        // until ClosePseudoConsole is called, so we must watch `hProcess` directly.
        let wait_shared = Arc::clone(&shared);
        let wait_events = events;
        let wait_wakeup = on_wakeup;
        let proc_raw = pi.hProcess.0 as usize;
        let wait_handle = thread::Builder::new()
            .name("ConPtyExitWatch".into())
            .spawn(move || {
                let hp = HANDLE(proc_raw as *mut c_void);
                let res = unsafe { WaitForSingleObject(hp, u32::MAX) };
                if res == WAIT_OBJECT_0
                    && wait_shared.running.load(Ordering::Acquire)
                    && !wait_shared.torn_down.load(Ordering::Acquire)
                {
                    // Brief 60ms grace window for ReadLoop to drain trailing output lines
                    thread::sleep(Duration::from_millis(60));
                    if wait_shared.running.load(Ordering::Acquire)
                        && !wait_shared.torn_down.load(Ordering::Acquire)
                    {
                        wait_shared.notify_exit_once(&wait_events, "本地终端已退出");
                        if let Some(ref cb) = wait_wakeup {
                            cb();
                        }
                        spawn_teardown(Arc::clone(&wait_shared), false);
                    }
                }
            })?;

        if let Ok(mut guard) = shared.handles.lock() {
            guard.read_handle = Some(read_handle);
            guard.wait_handle = Some(wait_handle);
        }

        Ok(Self {
            shared,
            write_lock: Mutex::new(()),
            command_line,
            pid: pi.dwProcessId,
        })
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.shared.running.load(Ordering::Acquire)
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        if !self.is_open() {
            return;
        }
        if let Ok(guard) = self.shared.handles.lock()
            && guard.hpc != 0
        {
            let size = COORD {
                X: cols.max(10) as i16,
                Y: rows.max(2) as i16,
            };
            unsafe {
                let _ = ResizePseudoConsole(HPCON(guard.hpc as isize), size);
            }
        }
    }

    pub fn write(&self, data: &[u8]) -> io::Result<()> {
        if !self.is_open() {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "ConPTY closed"));
        }
        if data.is_empty() {
            return Ok(());
        }
        let _w = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let in_write = {
            let guard = self.shared.handles.lock().unwrap_or_else(|e| e.into_inner());
            guard.in_write
        };
        if in_write == 0 {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "ConPTY closed"));
        }

        let h = HANDLE(in_write as *mut c_void);
        let mut rem = data;
        while !rem.is_empty() {
            let mut written = 0u32;
            unsafe {
                WriteFile(h, Some(rem), Some(&raw mut written), None)
                    .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;
            }
            if written == 0 {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "ConPTY write 0 bytes"));
            }
            rem = &rem[written as usize..];
        }
        Ok(())
    }

    /// Initiate non-blocking background teardown (safe to call from UI thread).
    pub fn close_async(&self) {
        spawn_teardown(Arc::clone(&self.shared), false);
    }

    /// Application-exit teardown with bounded wait (prevents Win32 `LdrShutdownProcess` Loader Lock deadlock).
    pub fn dispose_for_exit_blocking(&self, timeout: Duration) -> bool {
        spawn_teardown(Arc::clone(&self.shared), true);
        let deadline = Instant::now() + timeout;
        let mut done = self
            .shared
            .teardown_done
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        while !*done {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return false;
            }
            let (guard, _) = self
                .shared
                .teardown_cv
                .wait_timeout(done, rem)
                .unwrap_or_else(|e| e.into_inner());
            done = guard;
        }
        true
    }
}

impl Drop for ConPtySession {
    fn drop(&mut self) {
        spawn_teardown(Arc::clone(&self.shared), true);
    }
}

fn spawn_teardown(shared: Arc<SharedState>, immediate_terminate: bool) {
    if shared.torn_down.swap(true, Ordering::SeqCst) {
        return;
    }
    shared.running.store(false, Ordering::SeqCst);

    let _ = thread::Builder::new()
        .name("ConPtyTeardown".into())
        .spawn(move || {
            teardown_core(&shared, immediate_terminate);
            if let Ok(mut done) = shared.teardown_done.lock() {
                *done = true;
                shared.teardown_cv.notify_all();
            }
        });
}

fn teardown_core(shared: &SharedState, immediate_terminate: bool) {
    let (hpc, in_write, out_read, proc, thread_h, attr_list, heap, read_handle, wait_handle) = {
        let mut g = shared.handles.lock().unwrap_or_else(|e| e.into_inner());
        (
            std::mem::take(&mut g.hpc),
            std::mem::take(&mut g.in_write),
            std::mem::take(&mut g.out_read),
            std::mem::take(&mut g.proc),
            std::mem::take(&mut g.thread),
            std::mem::take(&mut g.attr_list),
            std::mem::take(&mut g.heap),
            g.read_handle.take(),
            g.wait_handle.take(),
        )
    };

    // Step 1: Close input write pipe (EOF -> shell exits cleanly when possible)
    if in_write != 0 {
        unsafe {
            let _ = CloseHandle(HANDLE(in_write as *mut c_void));
        }
    }

    // Step 2: Wait briefly for child process, then force TerminateProcess
    if proc != 0 {
        let hp = HANDLE(proc as *mut c_void);
        let wait_ms = if immediate_terminate { 80 } else { 300 };
        let res = unsafe { WaitForSingleObject(hp, wait_ms) };
        if res != WAIT_OBJECT_0 {
            unsafe {
                let _ = TerminateProcess(hp, 0);
                let _ = WaitForSingleObject(hp, 500);
            }
        }
    }

    // Step 3 (Win10 deadlock prevention): CancelSynchronousIo interrupts ReadFile on the read thread
    // BEFORE calling ClosePseudoConsole!
    let tid = shared.read_tid.load(Ordering::Acquire);
    if tid != 0 {
        unsafe {
            if let Ok(ht) = OpenThread(THREAD_TERMINATE, false, tid) {
                let _ = CancelSynchronousIo(ht);
                let _ = CloseHandle(ht);
            }
        }
    }

    // Step 4: ClosePseudoConsole (now safe on Win10 1809+ and Win11)
    if hpc != 0 {
        unsafe {
            ClosePseudoConsole(HPCON(hpc as isize));
        }
    }

    // Step 5: Close output pipe so reader unwinds even if CancelSynchronousIo raced
    if out_read != 0 {
        unsafe {
            let _ = CloseHandle(HANDLE(out_read as *mut c_void));
        }
    }

    // Step 6: Join reader & exit-watcher threads cleanly
    if let Some(rh) = read_handle
        && rh.thread().id() != thread::current().id()
    {
        let _ = rh.join();
    }
    if let Some(wh) = wait_handle
        && wh.thread().id() != thread::current().id()
    {
        let _ = wh.join();
    }

    // Step 7: Release remaining OS handles & attribute list
    unsafe {
        if proc != 0 {
            let _ = CloseHandle(HANDLE(proc as *mut c_void));
        }
        if thread_h != 0 {
            let _ = CloseHandle(HANDLE(thread_h as *mut c_void));
        }
        if attr_list != 0 {
            DeleteProcThreadAttributeList(LPPROC_THREAD_ATTRIBUTE_LIST(attr_list as *mut c_void));
            if heap != 0 {
                let _ = HeapFree(
                    HANDLE(heap as *mut c_void),
                    HEAP_FLAGS(0),
                    Some(attr_list as *const c_void),
                );
            }
        }
    }
}
