//! Process memory (Working Set & Private Bytes) metrics for Spike verification.

#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessMemoryMetrics {
    pub working_set_bytes: u64,
    pub private_bytes: u64,
}

impl ProcessMemoryMetrics {
    #[must_use]
    pub fn working_set_mib(self) -> f64 {
        self.working_set_bytes as f64 / (1024.0 * 1024.0)
    }

    #[must_use]
    pub fn private_mib(self) -> f64 {
        self.private_bytes as f64 / (1024.0 * 1024.0)
    }
}

#[must_use]
pub fn current_process_memory() -> ProcessMemoryMetrics {
    #[cfg(windows)]
    {
        use std::mem::{size_of, zeroed};
        use windows::Win32::System::ProcessStatus::{
            K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
        };
        use windows::Win32::System::Threading::GetCurrentProcess;

        unsafe {
            let mut counters: PROCESS_MEMORY_COUNTERS_EX = zeroed();
            counters.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            let ok = K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&raw mut counters).cast(),
                counters.cb,
            );
            if ok.as_bool() {
                return ProcessMemoryMetrics {
                    working_set_bytes: counters.WorkingSetSize as u64,
                    private_bytes: counters.PrivateUsage as u64,
                };
            }
        }
        ProcessMemoryMetrics::default()
    }
    #[cfg(not(windows))]
    {
        ProcessMemoryMetrics::default()
    }
}
