//! Global performance profile — 1:1 Rust port of `SerialTool.App/Services/PerformanceProfile.cs`.
//!
//! Evaluates GPU render tier, CPU core count, and available memory to classify hardware into
//! Standard vs LowPower profiles, providing all centralized tunable limits and shadow toggles.

/// Performance mode persisted as `"auto" | "standard" | "lowpower"` in `ui_settings.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PerformanceMode {
    #[default]
    Auto = 0,
    Standard = 1,
    LowPower = 2,
}

/// 4 GiB available-memory threshold below which Auto mode selects LowPower.
pub const LOW_MEMORY_THRESHOLD_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// Logical CPU core threshold (<= 2) for Auto LowPower.
pub const LOW_CPU_CORE_THRESHOLD: usize = 2;
/// Minimum GPU hardware acceleration tier (Tier 2 = full hardware acceleration).
pub const MIN_FULL_GPU_RENDER_TIER: u32 = 2;

#[derive(Debug, Clone)]
pub struct PerformanceProfile {
    mode: PerformanceMode,
    is_auto_detected_low_power: bool,
    auto_detected_reason: String,
    change_seq: u64,
}

impl Default for PerformanceProfile {
    fn default() -> Self {
        Self::probe_current_host()
    }
}

impl PerformanceProfile {
    /// Probe the current host's CPU count and system memory to initialize Auto detection.
    #[must_use]
    pub fn probe_current_host() -> Self {
        let cpu_count = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(4);
        let mem_bytes = probe_total_memory_bytes();
        // OpenGL / glow or wgpu hardware context assumed Tier 2 unless overridden.
        Self::for_hardware(MIN_FULL_GPU_RENDER_TIER, cpu_count, mem_bytes)
    }

    /// Deterministic constructor for unit tests and hardware-profile verification.
    #[must_use]
    pub fn for_hardware(
        render_tier_major: u32,
        processor_count: usize,
        total_available_memory_bytes: u64,
    ) -> Self {
        let (is_low, reason) = evaluate_hardware(
            render_tier_major,
            processor_count,
            total_available_memory_bytes,
        );
        Self {
            mode: PerformanceMode::Auto,
            is_auto_detected_low_power: is_low,
            auto_detected_reason: reason,
            change_seq: 0,
        }
    }

    #[must_use]
    pub const fn mode(&self) -> PerformanceMode {
        self.mode
    }

    /// Set mode; returns `true` if mode changed (idempotent on same value).
    pub fn set_mode(&mut self, next: PerformanceMode) -> bool {
        if self.mode == next {
            return false;
        }
        self.mode = next;
        self.change_seq += 1;
        true
    }

    #[must_use]
    pub const fn change_seq(&self) -> u64 {
        self.change_seq
    }

    #[must_use]
    pub const fn is_low_power(&self) -> bool {
        match self.mode {
            PerformanceMode::LowPower => true,
            PerformanceMode::Standard => false,
            PerformanceMode::Auto => self.is_auto_detected_low_power,
        }
    }

    #[must_use]
    pub const fn is_auto_detected_low_power(&self) -> bool {
        self.is_auto_detected_low_power
    }

    #[must_use]
    pub fn auto_detected_reason(&self) -> &str {
        &self.auto_detected_reason
    }

    /// Concise Chinese readout matching `PaletteFlyout.xaml` (`自动 · 当前标准` / `自动 · 省电 (...)` / `手动 · 标准` / `手动 · 省电`).
    #[must_use]
    pub fn readout_text(&self) -> String {
        match self.mode {
            PerformanceMode::Auto => {
                if self.is_auto_detected_low_power {
                    format!("自动 · 省电 ({})", self.auto_detected_reason)
                } else {
                    "自动 · 当前标准".to_owned()
                }
            }
            PerformanceMode::Standard => "手动 · 标准".to_owned(),
            PerformanceMode::LowPower => "手动 · 省电".to_owned(),
        }
    }

    // ---------- Centralized tunable tables (1:1 with PerformanceProfile.cs) ----------

    #[must_use]
    pub const fn rx_max_lines(&self) -> usize {
        if self.is_low_power() { 1000 } else { 2000 }
    }

    #[must_use]
    pub const fn rx_trim_threshold(&self) -> usize {
        if self.is_low_power() { 120_000 } else { 240_000 }
    }

    #[must_use]
    pub const fn rx_trim_keep(&self) -> usize {
        if self.is_low_power() { 90_000 } else { 180_000 }
    }

    #[must_use]
    pub const fn terminal_scrollback(&self) -> usize {
        if self.is_low_power() { 2000 } else { 5000 }
    }

    #[must_use]
    pub const fn chart_wave_interval_ms(&self) -> u64 {
        if self.is_low_power() { 250 } else { 100 }
    }

    #[must_use]
    pub const fn chart_field_interval_ms(&self) -> u64 {
        if self.is_low_power() { 200 } else { 66 }
    }

    #[must_use]
    pub const fn chart_max_wave_points(&self) -> usize {
        if self.is_low_power() { 20_000 } else { 60_000 }
    }

    #[must_use]
    pub const fn stats_interval_ms(&self) -> u64 {
        if self.is_low_power() { 500 } else { 250 }
    }

    #[must_use]
    pub const fn adorner_max_rects(&self) -> usize {
        if self.is_low_power() { 200 } else { 400 }
    }

    #[must_use]
    pub const fn animations_enabled(&self) -> bool {
        !self.is_low_power()
    }

    #[must_use]
    pub const fn shadows_enabled(&self) -> bool {
        !self.is_low_power()
    }
}

/// Pure hardware classification matching `PerformanceProfile.EvaluateHardware` verbatim.
#[must_use]
pub fn evaluate_hardware(
    render_tier_major: u32,
    processor_count: usize,
    total_available_memory_bytes: u64,
) -> (bool, String) {
    let low_gpu = render_tier_major < MIN_FULL_GPU_RENDER_TIER;
    let low_cpu = processor_count > 0 && processor_count <= LOW_CPU_CORE_THRESHOLD;
    let low_mem =
        total_available_memory_bytes > 0 && total_available_memory_bytes < LOW_MEMORY_THRESHOLD_BYTES;

    if !low_gpu && !low_cpu && !low_mem {
        return (false, "标准硬件".to_owned());
    }
    if low_gpu && !low_cpu && !low_mem {
        return (true, "软件渲染 / 弱显存".to_owned());
    }
    if !low_gpu && low_cpu && !low_mem {
        return (true, "CPU ≤ 2 核".to_owned());
    }
    if !low_gpu && !low_cpu && low_mem {
        return (true, "内存 < 4 GB".to_owned());
    }

    let mut reasons = Vec::with_capacity(3);
    if low_gpu {
        reasons.push("软件渲染 / 弱显存");
    }
    if low_cpu {
        reasons.push("CPU ≤ 2 核");
    }
    if low_mem {
        reasons.push("内存 < 4 GB");
    }
    (true, reasons.join(" · "))
}

/// Parse persisted performance mode string (case-insensitive, supports Chinese aliases).
#[must_use]
pub fn parse_mode(s: Option<&str>) -> PerformanceMode {
    let Some(raw) = s else {
        return PerformanceMode::Auto;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return PerformanceMode::Auto;
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "standard" | "normal" | "1" | "标准" => PerformanceMode::Standard,
        "lowpower" | "low_power" | "low-power" | "low" | "eco" | "2" | "省电" | "低配" => {
            PerformanceMode::LowPower
        }
        _ => PerformanceMode::Auto,
    }
}

/// Format performance mode to canonical JSON string.
#[must_use]
pub const fn format_mode(mode: PerformanceMode) -> &'static str {
    match mode {
        PerformanceMode::Standard => "standard",
        PerformanceMode::LowPower => "lowpower",
        PerformanceMode::Auto => "auto",
    }
}

#[cfg(windows)]
fn probe_total_memory_bytes() -> u64 {
    #[repr(C)]
    struct MemoryStatusEx {
        dw_length: u32,
        dw_memory_load: u32,
        ull_total_phys: u64,
        ull_avail_phys: u64,
        ull_total_page_file: u64,
        ull_avail_page_file: u64,
        ull_total_virtual: u64,
        ull_avail_virtual: u64,
        ull_avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
    }
    let mut st = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    if unsafe { GlobalMemoryStatusEx(&raw mut st) != 0 } {
        st.ull_total_phys
    } else {
        16 * 1024 * 1024 * 1024
    }
}

#[cfg(not(windows))]
fn probe_total_memory_bytes() -> u64 {
    16 * 1024 * 1024 * 1024
}
