//! Zero-idle-overhead interactive animation engine faithful to SerialTool v1.8.5 WPF.
//!
//! Design guarantees:
//! - Exact v1.8.5 easing curves (`CubicEase EaseOut` everywhere, `QuadEase EaseIn` for closing fade).
//! - Respects `PerformanceProfile::animations_enabled()` (`Standard` / `Auto(Standard)` = smooth,
//!   `LowPower` / `省电` = instant 0ms snap with zero extra repaints).
//! - Zero bogus first-frame animations: scalar/bool/pill states snap silently on mount/first load
//!   (1:1 with `ToggleSwitchBehavior` and `SegmentedControl.cs`).
//! - Guaranteed finite convergence: once `elapsed >= duration`, `active` clears to `false` and
//!   `ctx.request_repaint()` is NEVER called again (zero idle CPU/GPU wakeups).

use egui::{Color32, Context, Id};

/// Easing curve families audited from v1.8.5 `MainWindow.xaml.cs`, `SegmentedControl.cs`,
/// `ToggleSwitchBehavior.cs`, `UpdateFlyout.xaml.cs`, `SupportFlyout.xaml.cs`, and `ToolsViewPanel.xaml.cs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EaseKind {
    /// `1 - (1 - t)^3` — primary v1.8.5 easing (`CubicEase { EasingMode = EaseOut }`).
    CubicOut,
    /// `t^2` — closing fade-out easing (`QuadraticEase { EasingMode = EaseIn }`).
    QuadIn,
    /// Linear interpolation.
    Linear,
}

impl EaseKind {
    #[inline]
    #[must_use]
    pub fn apply(self, t: f32) -> f32 {
        let clamped = t.clamp(0.0, 1.0);
        match self {
            Self::CubicOut => cubic_ease_out(clamped),
            Self::QuadIn => quad_ease_in(clamped),
            Self::Linear => clamped,
        }
    }
}

/// Exact `CubicEase { EasingMode = EaseOut }`: `1 - (1 - t)^3`.
/// Non-finite inputs (`NaN` / `±Inf`) clamp safely to `1.0` so animations never stall or corrupt layout.
#[inline]
#[must_use]
pub fn cubic_ease_out(t: f32) -> f32 {
    if !t.is_finite() {
        return 1.0;
    }
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

/// Exact `QuadraticEase { EasingMode = EaseIn }`: `t^2`.
/// Non-finite inputs clamp safely to `1.0`.
#[inline]
#[must_use]
pub fn quad_ease_in(t: f32) -> f32 {
    if !t.is_finite() {
        return 1.0;
    }
    let t = t.clamp(0.0, 1.0);
    t * t
}

/// Exact linear interpolation with guaranteed endpoint identity at `0.0` and `1.0`.
/// Non-finite inputs fall back safely to finite endpoints (never propagating `NaN` into rects).
#[inline]
#[must_use]
pub fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    if !t.is_finite() {
        return if b.is_finite() { b } else if a.is_finite() { a } else { 0.0 };
    }
    if !a.is_finite() || !b.is_finite() {
        return if b.is_finite() { b } else if a.is_finite() { a } else { 0.0 };
    }
    if t <= 0.0 {
        a
    } else if t >= 1.0 {
        b
    } else {
        a + (b - a) * t
    }
}

/// Channel-wise unmultiplied sRGBA interpolation between two `Color32` values.
#[inline]
#[must_use]
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    if !t.is_finite() || t >= 1.0 {
        return b;
    }
    if t <= 0.0 {
        return a;
    }
    let [ar, ag, ab, aa] = a.to_srgba_unmultiplied();
    let [br, bg, bb, ba] = b.to_srgba_unmultiplied();
    let mix = |x: u8, y: u8| -> u8 {
        (f32::from(x) + (f32::from(y) - f32::from(x)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(mix(ar, br), mix(ag, bg), mix(ab, bb), mix(aa, ba))
}

/// Scale a color's alpha by `factor` in `0.0..=1.0`.
#[inline]
#[must_use]
pub fn scale_alpha(c: Color32, factor: f32) -> Color32 {
    if !factor.is_finite() {
        return c;
    }
    let f = factor.clamp(0.0, 1.0);
    if f >= 0.999 {
        return c;
    }
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let na = (f32::from(a) * f).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(r, g, b, na)
}

// =========================================================================
// Deterministic, headless-testable scalar transition primitives
// =========================================================================

/// Single-value eased animation state with guaranteed finite convergence.
#[derive(Debug, Clone, Copy)]
pub struct ScalarAnim {
    from: f32,
    to: f32,
    current: f32,
    start_time: f64,
    duration_sec: f32,
    easing: EaseKind,
    active: bool,
}

impl ScalarAnim {
    /// Construct an already-settled animation at `initial` (zero first-frame animation).
    #[must_use]
    pub const fn settled(initial: f32) -> Self {
        Self {
            from: initial,
            to: initial,
            current: initial,
            start_time: 0.0,
            duration_sec: 0.0,
            easing: EaseKind::CubicOut,
            active: false,
        }
    }

    /// Construct a fresh animation starting from `from` toward `to` at `now_sec`.
    #[must_use]
    pub fn started(
        from: f32,
        to: f32,
        now_sec: f64,
        duration_sec: f32,
        easing: EaseKind,
        enabled: bool,
    ) -> Self {
        let safe_to = if to.is_finite() { to } else { 0.0 };
        let safe_from = if from.is_finite() { from } else { safe_to };
        if !enabled
            || !now_sec.is_finite()
            || !duration_sec.is_finite()
            || duration_sec <= 0.0
            || (safe_to - safe_from).abs() < 1e-4
        {
            return Self::settled(safe_to);
        }
        Self {
            from: safe_from,
            to: safe_to,
            current: safe_from,
            start_time: now_sec,
            duration_sec,
            easing,
            active: true,
        }
    }

    /// Snap immediately to `value` and stop animating.
    pub fn snap(&mut self, value: f32) {
        let safe = if value.is_finite() { value } else { 0.0 };
        self.from = safe;
        self.to = safe;
        self.current = safe;
        self.active = false;
    }

    /// Update target value; smoothly retargets from `self.current` if `enabled` is true,
    /// or snaps immediately to `target` in `LowPower` mode.
    pub fn set_target(
        &mut self,
        target: f32,
        now_sec: f64,
        duration_sec: f32,
        easing: EaseKind,
        enabled: bool,
    ) {
        let safe_target = if target.is_finite() { target } else { self.current };
        if !enabled || !now_sec.is_finite() || !duration_sec.is_finite() || duration_sec <= 0.0 {
            self.snap(safe_target);
            return;
        }
        if (safe_target - self.to).abs() < 1e-4 {
            return;
        }
        // Sample up to `now_sec` before retargeting so mid-flight reversals are seamless!
        let _ = self.sample(now_sec, true);
        if (safe_target - self.current).abs() < 1e-4 {
            self.snap(safe_target);
            return;
        }
        self.from = self.current;
        self.to = safe_target;
        self.start_time = now_sec;
        self.duration_sec = duration_sec;
        self.easing = easing;
        self.active = true;
    }

    /// Advance and return `(current_value, is_still_animating)`.
    /// Once `now_sec - start_time >= duration_sec`, snaps cleanly to `to` and returns `is_animating = false`.
    pub fn sample(&mut self, now_sec: f64, enabled: bool) -> (f32, bool) {
        if !self.active {
            return (self.current, false);
        }
        if !enabled
            || !now_sec.is_finite()
            || !self.duration_sec.is_finite()
            || self.duration_sec <= 0.0
        {
            self.snap(self.to);
            return (self.current, false);
        }
        let elapsed = (now_sec - self.start_time).max(0.0) as f32;
        if !elapsed.is_finite() || elapsed >= self.duration_sec {
            self.snap(self.to);
            return (self.current, false);
        }
        let raw_t = (elapsed / self.duration_sec).clamp(0.0, 1.0);
        let eased = self.easing.apply(raw_t);
        self.current = lerp_f32(self.from, self.to, eased);
        (self.current, true)
    }

    #[must_use]
    pub const fn value(&self) -> f32 {
        self.current
    }

    #[must_use]
    pub const fn target(&self) -> f32 {
        self.to
    }

    #[must_use]
    pub const fn is_animating(&self) -> bool {
        self.active
    }
}

/// Evaluated visual state for the v1.8.5 Copy Toast (`ToolsViewPanel.xaml.cs`:
/// 150ms fade-in / 160ms slide-up -> 1600ms hold -> 220ms fade-out / slide-down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToastAnimSample {
    pub opacity: f32,
    pub y_offset: f32,
    pub visible: bool,
    pub animating: bool,
    /// When stationary during the hold window, how many seconds until exit begins.
    pub next_wake_sec: Option<f32>,
}

pub const TOAST_ENTER_OPACITY_SEC: f32 = 0.15;
pub const TOAST_ENTER_SLIDE_SEC: f32 = 0.16;
pub const TOAST_HOLD_SEC: f32 = 1.60;
pub const TOAST_EXIT_SEC: f32 = 0.22;
pub const TOAST_TOTAL_SEC: f32 = TOAST_ENTER_SLIDE_SEC + TOAST_HOLD_SEC + TOAST_EXIT_SEC;

/// Evaluate the v1.8.5 Copy Toast curve at `elapsed_sec` since trigger.
/// In `LowPower` mode (`animations_enabled == false`), displays at full opacity (`y_offset = 0`)
/// for `TOAST_HOLD_SEC` with `animating = false` and a single scheduled dismiss wakeup.
#[must_use]
pub fn eval_toast_anim(elapsed_sec: f32, animations_enabled: bool) -> ToastAnimSample {
    if !elapsed_sec.is_finite() {
        return ToastAnimSample {
            opacity: 0.0,
            y_offset: 0.0,
            visible: false,
            animating: false,
            next_wake_sec: None,
        };
    }
    let t = elapsed_sec.max(0.0);
    if !animations_enabled {
        if t >= TOAST_HOLD_SEC {
            return ToastAnimSample {
                opacity: 0.0,
                y_offset: 0.0,
                visible: false,
                animating: false,
                next_wake_sec: None,
            };
        }
        return ToastAnimSample {
            opacity: 1.0,
            y_offset: 0.0,
            visible: true,
            animating: false,
            next_wake_sec: Some((TOAST_HOLD_SEC - t).max(0.01)),
        };
    }

    let hold_end = TOAST_ENTER_SLIDE_SEC + TOAST_HOLD_SEC;
    if t < TOAST_ENTER_SLIDE_SEC {
        let op_t = cubic_ease_out((t / TOAST_ENTER_OPACITY_SEC).clamp(0.0, 1.0));
        let sl_t = cubic_ease_out((t / TOAST_ENTER_SLIDE_SEC).clamp(0.0, 1.0));
        ToastAnimSample {
            opacity: op_t,
            y_offset: lerp_f32(8.0, 0.0, sl_t),
            visible: true,
            animating: true,
            next_wake_sec: None,
        }
    } else if t < hold_end {
        ToastAnimSample {
            opacity: 1.0,
            y_offset: 0.0,
            visible: true,
            animating: false,
            next_wake_sec: Some((hold_end - t).max(0.01)),
        }
    } else if t < TOAST_TOTAL_SEC {
        let ex_t = cubic_ease_out(((t - hold_end) / TOAST_EXIT_SEC).clamp(0.0, 1.0));
        ToastAnimSample {
            opacity: lerp_f32(1.0, 0.0, ex_t),
            y_offset: lerp_f32(0.0, 6.0, ex_t),
            visible: true,
            animating: true,
            next_wake_sec: None,
        }
    } else {
        ToastAnimSample {
            opacity: 0.0,
            y_offset: 6.0,
            visible: false,
            animating: false,
            next_wake_sec: None,
        }
    }
}

/// Deterministic highlight pulse evaluator (e.g., Chart byte-chip jump & Template anatomy jump).
/// Returns `(intensity 0.0..=1.0, is_animating)`.
/// In `LowPower` mode, returns `(0.0, false)` immediately (zero animation repaints).
#[must_use]
pub fn eval_pulse_anim(elapsed_sec: f32, duration_sec: f32, animations_enabled: bool) -> (f32, bool) {
    if !animations_enabled
        || !elapsed_sec.is_finite()
        || !duration_sec.is_finite()
        || duration_sec <= 0.0
        || elapsed_sec < 0.0
        || elapsed_sec >= duration_sec
    {
        return (0.0, false);
    }
    let norm = (elapsed_sec / duration_sec).clamp(0.0, 1.0);
    // Quick 15% attack, smooth cubic decay to 0
    let intensity = if norm < 0.15 {
        cubic_ease_out(norm / 0.15)
    } else {
        let decay = (norm - 0.15) / 0.85;
        1.0 - cubic_ease_out(decay)
    };
    (intensity.clamp(0.0, 1.0), true)
}

// =========================================================================
// `egui::Context` global gate & per-widget animation state helpers
// =========================================================================

fn anim_enabled_key() -> Id {
    Id::NULL.with("serialtool_animations_enabled")
}

/// Sync the global animation gate from `PerformanceProfile::animations_enabled()`.
pub fn set_animations_enabled(ctx: &Context, enabled: bool) {
    ctx.data_mut(|d| d.insert_temp(anim_enabled_key(), enabled));
}

/// Query whether interactive animations are currently enabled for this `egui::Context`.
/// Defaults to `true` when unset (e.g., standalone widget unit tests).
#[must_use]
pub fn animations_enabled(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(anim_enabled_key()).unwrap_or(true))
}

/// Animate any scalar `f32` value smoothly toward `target` using `easing` over `duration_sec`.
/// Snaps silently on first frame so widgets never animate spuriously on mount.
/// Requests repaint ONLY while actively transitioning.
#[must_use]
pub fn animate_scalar(
    ctx: &Context,
    id: Id,
    target: f32,
    duration_sec: f32,
    easing: EaseKind,
) -> f32 {
    let enabled = animations_enabled(ctx);
    let now = ctx.input(|i| i.time);
    let mut anim = ctx
        .data(|d| d.get_temp::<ScalarAnim>(id))
        .unwrap_or_else(|| ScalarAnim::settled(target));
    anim.set_target(target, now, duration_sec, easing, enabled);
    let (val, active) = anim.sample(now, enabled);
    ctx.data_mut(|d| d.insert_temp(id, anim));
    if active {
        ctx.request_repaint();
    }
    val
}

/// Immediately snap an existing `animate_scalar` entry to `value` and mark it settled
/// (zero pending repaints). Used when leaving a view mid-animation (matching WPF v1.8.5
/// `ApplyToolsPanelStateImmediate` / `ApplySidebarCollapsedStateImmediate`).
pub fn snap_scalar(ctx: &Context, id: Id, value: f32) {
    ctx.data_mut(|d| d.insert_temp(id, ScalarAnim::settled(value)));
}

/// Animate a boolean state (`0.0` ↔ `1.0`) with separate on/off durations (`CubicEase EaseOut`),
/// matching v1.8.5 `ToggleSwitchBehavior` (e.g., `0.18s` on / `0.16s` off, zero first-frame bounce).
#[must_use]
pub fn animate_bool_cubic(
    ctx: &Context,
    id: Id,
    value: bool,
    dur_on_sec: f32,
    dur_off_sec: f32,
) -> f32 {
    let target = if value { 1.0 } else { 0.0 };
    let dur = if value { dur_on_sec } else { dur_off_sec };
    animate_scalar(ctx, id, target, dur, EaseKind::CubicOut)
}

/// Fast micro-interaction hover/press interpolation (`110ms` `CubicEase EaseOut`).
#[must_use]
pub fn animate_hover(ctx: &Context, id: Id, hovered: bool) -> f32 {
    animate_bool_cubic(ctx, id, hovered, 0.11, 0.12)
}

#[derive(Debug, Clone, Copy)]
struct SegPillState {
    selected: usize,
    x: ScalarAnim,
    w: ScalarAnim,
    initialized: bool,
}

/// Smooth sliding active pill `(x, width)` for v1.8.5 `SegmentedControl` (`220ms CubicEase EaseOut`).
/// Snaps cleanly on initial layout or when layout shifts without a selection change;
/// animates smoothly whenever `selected` changes (unless `LowPower` mode is active).
#[must_use]
pub fn animate_segment_pill(
    ctx: &Context,
    id: Id,
    selected: usize,
    target_x: f32,
    target_w: f32,
) -> (f32, f32) {
    let enabled = animations_enabled(ctx);
    let now = ctx.input(|i| i.time);
    let dur = 0.22_f32;

    let mut st = ctx.data(|d| d.get_temp::<SegPillState>(id)).unwrap_or(SegPillState {
        selected,
        x: ScalarAnim::settled(target_x),
        w: ScalarAnim::settled(target_w),
        initialized: false,
    });

    if !st.initialized || !enabled {
        st.selected = selected;
        st.x.snap(target_x);
        st.w.snap(target_w);
        st.initialized = true;
    } else if st.selected != selected {
        st.selected = selected;
        st.x.set_target(target_x, now, dur, EaseKind::CubicOut, true);
        st.w.set_target(target_w, now, dur, EaseKind::CubicOut, true);
    } else if !st.x.is_animating() && !st.w.is_animating() {
        // Track window resize / parent shift smoothly without bogus slide
        st.x.snap(target_x);
        st.w.snap(target_w);
    } else {
        // Keep target synchronized if parent resized mid-flight
        if (st.x.target() - target_x).abs() > 0.5 {
            st.x.set_target(target_x, now, dur * 0.5, EaseKind::CubicOut, true);
        }
        if (st.w.target() - target_w).abs() > 0.5 {
            st.w.set_target(target_w, now, dur * 0.5, EaseKind::CubicOut, true);
        }
    }

    let (x, ax) = st.x.sample(now, enabled);
    let (w, aw) = st.w.sample(now, enabled);
    ctx.data_mut(|d| d.insert_temp(id, st));
    if ax || aw {
        ctx.request_repaint();
    }
    (x, w)
}

#[derive(Debug, Clone, Copy)]
struct EntranceState {
    was_open: bool,
    last_frame: u64,
    opacity: ScalarAnim,
    slide: ScalarAnim,
}

/// Flyout / Modal / Reveal entrance transition (`UpdateFlyout.xaml.cs` / `SupportFlyout.xaml.cs`:
/// opacity `0 → 1` over `dur_opacity_sec` and slide `initial_offset → 0` over `dur_slide_sec`).
/// Automatically detects reopening even when the caller skips invoking it on closed frames
/// (via `ctx.cumulative_frame_nr()` gap detection), and resets immediately when `is_open == false`.
#[must_use]
pub fn animate_entrance(
    ctx: &Context,
    id: Id,
    is_open: bool,
    initial_offset: f32,
    dur_opacity_sec: f32,
    dur_slide_sec: f32,
) -> (f32, f32) {
    let enabled = animations_enabled(ctx);
    let now = ctx.input(|i| i.time);
    let frame_nr = ctx.cumulative_frame_nr();

    let mut st = ctx
        .data(|d| d.get_temp::<EntranceState>(id))
        .unwrap_or(EntranceState {
            was_open: false,
            last_frame: 0,
            opacity: ScalarAnim::settled(0.0),
            slide: ScalarAnim::settled(initial_offset),
        });

    if !is_open {
        st.was_open = false;
        st.last_frame = frame_nr;
        st.opacity.snap(0.0);
        st.slide.snap(initial_offset);
        ctx.data_mut(|d| d.insert_temp(id, st));
        return (0.0, initial_offset);
    }

    // Re-trigger entrance if transitioning from closed OR if widget wasn't rendered last frame.
    let reopened = !st.was_open || frame_nr > st.last_frame.saturating_add(1);
    st.last_frame = frame_nr;
    if reopened {
        st.was_open = true;
        st.opacity =
            ScalarAnim::started(0.0, 1.0, now, dur_opacity_sec, EaseKind::CubicOut, enabled);
        st.slide = ScalarAnim::started(
            initial_offset,
            0.0,
            now,
            dur_slide_sec,
            EaseKind::CubicOut,
            enabled,
        );
    }

    let (op, a_op) = st.opacity.sample(now, enabled);
    let (sl, a_sl) = st.slide.sample(now, enabled);
    ctx.data_mut(|d| d.insert_temp(id, st));
    if a_op || a_sl {
        ctx.request_repaint();
    }
    (op, sl)
}

#[derive(Debug, Clone, Copy)]
struct ViewSlideState {
    last_idx: usize,
    offset_x: ScalarAnim,
    opacity: ScalarAnim,
    initialized: bool,
}

/// Directional horizontal slide + opacity fade-in for tabbed views (`MainWindow.SwitchActiveView`,
/// `ChartView` tabs, `Toolkit` sub-tabs, and `ConnForm` Serial/TCP/SSH switchers).
/// Returns `(offset_x, opacity, is_animating)`.
#[must_use]
pub fn animate_directional_switch(
    ctx: &Context,
    id: Id,
    active_idx: usize,
    travel_px: f32,
    dur_x_sec: f32,
    dur_opacity_sec: f32,
) -> (f32, f32, bool) {
    let enabled = animations_enabled(ctx);
    let now = ctx.input(|i| i.time);

    let mut st = ctx
        .data(|d| d.get_temp::<ViewSlideState>(id))
        .unwrap_or(ViewSlideState {
            last_idx: active_idx,
            offset_x: ScalarAnim::settled(0.0),
            opacity: ScalarAnim::settled(1.0),
            initialized: false,
        });

    if !st.initialized || !enabled {
        st.last_idx = active_idx;
        st.offset_x.snap(0.0);
        st.opacity.snap(1.0);
        st.initialized = true;
    } else if st.last_idx != active_idx {
        let dir = if active_idx > st.last_idx { 1.0 } else { -1.0 };
        st.last_idx = active_idx;
        st.offset_x = ScalarAnim::started(
            dir * travel_px,
            0.0,
            now,
            dur_x_sec,
            EaseKind::CubicOut,
            true,
        );
        st.opacity = ScalarAnim::started(
            0.18,
            1.0,
            now,
            dur_opacity_sec,
            EaseKind::CubicOut,
            true,
        );
    }

    let (ox, ax) = st.offset_x.sample(now, enabled);
    let (op, ao) = st.opacity.sample(now, enabled);
    ctx.data_mut(|d| d.insert_temp(id, st));
    let active = ax || ao;
    if active {
        ctx.request_repaint();
    }
    (ox, op, active)
}

/// Snapshot of a simultaneous dual-layer horizontal cross-slide transition matching v1.8.5 WPF
/// (`AnimateConnForm`, `AnimateSshAuthForm`, `ChartViewPanel`, `Toolkit` sub-tabs, `MainWindow`).
/// When `outgoing` is `Some((prev_idx, out_x, out_opacity))`, paint the outgoing layer non-interactively
/// behind the incoming layer `(in_x, in_opacity)` inside the shared clip rect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DualCrossSlideSample {
    pub outgoing: Option<(usize, f32, f32)>,
    pub in_x: f32,
    pub in_opacity: f32,
    pub is_animating: bool,
}

#[derive(Debug, Clone, Copy)]
struct DualCrossSlideState {
    active_idx: usize,
    prev_idx: Option<usize>,
    out_x: ScalarAnim,
    out_op: ScalarAnim,
    in_x: ScalarAnim,
    in_op: ScalarAnim,
    initialized: bool,
}

/// Simultaneous outgoing + incoming directional cross-slide matching v1.8.5 WPF exact curves:
/// - Outgoing: `0 -> -dir * travel * out_ratio` over `dur_out_x`, opacity `1 -> 0` over `dur_out_op` (`CubicOut`)
/// - Incoming: `dir * travel -> 0` over `dur_in_x`, opacity `0 -> 1` over `dur_in_op` (`CubicOut`)
/// - Snaps in 0ms in `LowPower` mode and stops requesting repaints the instant all 4 channels settle.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn animate_dual_cross_slide(
    ctx: &Context,
    id: Id,
    active_idx: usize,
    travel_px: f32,
    out_ratio: f32,
    dur_out_x: f32,
    dur_out_op: f32,
    dur_in_x: f32,
    dur_in_op: f32,
) -> DualCrossSlideSample {
    let enabled = animations_enabled(ctx);
    let now = ctx.input(|i| i.time);

    let mut st = ctx
        .data(|d| d.get_temp::<DualCrossSlideState>(id))
        .unwrap_or(DualCrossSlideState {
            active_idx,
            prev_idx: None,
            out_x: ScalarAnim::settled(0.0),
            out_op: ScalarAnim::settled(0.0),
            in_x: ScalarAnim::settled(0.0),
            in_op: ScalarAnim::settled(1.0),
            initialized: false,
        });

    if !st.initialized || !enabled {
        st.active_idx = active_idx;
        st.prev_idx = None;
        st.out_x.snap(0.0);
        st.out_op.snap(0.0);
        st.in_x.snap(0.0);
        st.in_op.snap(1.0);
        st.initialized = true;
    } else if st.active_idx != active_idx {
        let old_idx = st.active_idx;
        let dir = if active_idx > old_idx { 1.0 } else { -1.0 };
        let travel = if travel_px.is_finite() {
            travel_px.max(0.0)
        } else {
            0.0
        };
        let out_travel = travel * out_ratio.clamp(0.1, 1.2);
        let (cur_in_x, _) = st.in_x.sample(now, true);
        let (cur_in_op, _) = st.in_op.sample(now, true);

        // If reversing right back to the outgoing layer mid-flight, resume smoothly from its current pose!
        let (in_start_x, in_start_op) = if st.prev_idx == Some(active_idx) && st.out_op.value() > 0.02 {
            let (ox, _) = st.out_x.sample(now, true);
            let (oo, _) = st.out_op.sample(now, true);
            (ox, oo)
        } else {
            (dir * travel, 0.0)
        };

        st.prev_idx = Some(old_idx);
        st.active_idx = active_idx;
        st.out_x = ScalarAnim::started(cur_in_x, -dir * out_travel, now, dur_out_x, EaseKind::CubicOut, true);
        st.out_op = ScalarAnim::started(cur_in_op, 0.0, now, dur_out_op, EaseKind::CubicOut, true);
        st.in_x = ScalarAnim::started(in_start_x, 0.0, now, dur_in_x, EaseKind::CubicOut, true);
        st.in_op = ScalarAnim::started(in_start_op, 1.0, now, dur_in_op, EaseKind::CubicOut, true);
    }

    let (ox, aox) = st.out_x.sample(now, enabled);
    let (oo, aoo) = st.out_op.sample(now, enabled);
    let (ix, aix) = st.in_x.sample(now, enabled);
    let (io, aio) = st.in_op.sample(now, enabled);

    let out_active = aox || aoo;
    let in_active = aix || aio;
    if !out_active && oo <= 0.005 {
        st.prev_idx = None;
    }

    let outgoing = st
        .prev_idx
        .filter(|_| out_active || oo > 0.005)
        .map(|idx| (idx, ox, oo.clamp(0.0, 1.0)));
    let active = out_active || in_active;

    ctx.data_mut(|d| d.insert_temp(id, st));
    if active {
        ctx.request_repaint();
    }
    DualCrossSlideSample {
        outgoing,
        in_x: ix,
        in_opacity: io.clamp(0.0, 1.0),
        is_animating: active,
    }
}

/// Evaluate a one-shot 0..TAU (`360°`) `CubicEase EaseOut` rotation triggered when `trigger_seq` increments
/// (exact v1.8.5 `RefreshSpin`: 420ms `CubicOut`). Returns angle in radians; 0ms snap in `LowPower`.
#[must_use]
pub fn animate_spin_360(
    ctx: &Context,
    id: Id,
    trigger_seq: u64,
    duration_sec: f32,
) -> f32 {
    let enabled = animations_enabled(ctx);
    let now = ctx.input(|i| i.time);
    let mut st = ctx
        .data(|d| d.get_temp::<TriggerAnimState>(id))
        .unwrap_or(TriggerAnimState {
            last_seq: trigger_seq,
            start_time: now,
            active: false,
        });

    if trigger_seq != st.last_seq {
        st.last_seq = trigger_seq;
        if enabled && trigger_seq > 0 && duration_sec > 0.0 {
            st.start_time = now;
            st.active = true;
        } else {
            st.active = false;
        }
    }

    if !st.active || !enabled || duration_sec <= 0.0 {
        st.active = false;
        ctx.data_mut(|d| d.insert_temp(id, st));
        return 0.0;
    }

    let elapsed = (now - st.start_time).max(0.0) as f32;
    if !elapsed.is_finite() || elapsed >= duration_sec {
        st.active = false;
        ctx.data_mut(|d| d.insert_temp(id, st));
        return 0.0;
    }

    let t = cubic_ease_out((elapsed / duration_sec).clamp(0.0, 1.0));
    ctx.data_mut(|d| d.insert_temp(id, st));
    ctx.request_repaint();
    t * std::f32::consts::TAU
}

/// Paint a translated/clipped child UI inside `child_rect`, strictly clipped to
/// `clip_rect.intersect(ui.clip_rect())`, with `opacity` and optional `disabled` — WITHOUT
/// calling `advance_cursor_after_rect` on the parent `Ui`!
///
/// Unlike `ui.scope_builder(UiBuilder::new().max_rect(shifted), ...)`, which expands the parent's
/// `min_rect` and moves its cursor (blowing up cards, drawers, and `ScrollArea` bounds whenever
/// a child slides by `±dx`), `paint_clipped_child` keeps the parent container's geometry 100%
/// invariant (`0.00px` mutation) on every animation frame, matching WPF's post-layout
/// `RenderTransform` + `ClipToBounds`.
pub fn paint_clipped_child<R>(
    ui: &mut egui::Ui,
    id_salt: impl egui::AsIdSalt,
    clip_rect: egui::Rect,
    child_rect: egui::Rect,
    opacity: f32,
    disabled: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, egui::Rect) {
    let mut builder = egui::UiBuilder::new().id_salt(id_salt).max_rect(child_rect);
    if disabled {
        builder = builder.disabled();
    }
    let mut child_ui = ui.new_child(builder);
    child_ui.set_clip_rect(clip_rect.intersect(ui.clip_rect()));
    child_ui.multiply_opacity(opacity.clamp(0.0, 1.0));
    let ret = add_contents(&mut child_ui);
    let used = child_ui.min_rect();
    (ret, used)
}

#[derive(Debug, Clone, Copy)]
struct TriggerAnimState {
    last_seq: u64,
    start_time: f64,
    active: bool,
}

/// Evaluate a finite pulse (`0.0..=1.0`) triggered whenever `trigger_seq` increments.
/// Stops requesting repaints automatically after `duration_sec`.
#[must_use]
pub fn animate_pulse_seq(
    ctx: &Context,
    id: Id,
    trigger_seq: u64,
    duration_sec: f32,
) -> f32 {
    let enabled = animations_enabled(ctx);
    let now = ctx.input(|i| i.time);

    let mut st = ctx
        .data(|d| d.get_temp::<TriggerAnimState>(id))
        .unwrap_or(TriggerAnimState {
            last_seq: trigger_seq,
            start_time: now,
            active: false,
        });

    if trigger_seq != st.last_seq {
        st.last_seq = trigger_seq;
        if enabled && trigger_seq > 0 {
            st.start_time = now;
            st.active = true;
        } else {
            st.active = false;
        }
    }

    if !st.active || !enabled {
        st.active = false;
        ctx.data_mut(|d| d.insert_temp(id, st));
        return 0.0;
    }

    let elapsed = (now - st.start_time).max(0.0) as f32;
    let (intensity, still_active) = eval_pulse_anim(elapsed, duration_sec, enabled);
    st.active = still_active;
    ctx.data_mut(|d| d.insert_temp(id, st));
    if still_active {
        ctx.request_repaint();
    }
    intensity
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cubic_ease_out_matches_v185_endpoints_and_monotonicity() {
        assert_eq!(cubic_ease_out(0.0), 0.0);
        assert_eq!(cubic_ease_out(1.0), 1.0);
        // At t=0.5, 1 - 0.5^3 = 0.875 (fast ease-out, zero overshoot!)
        assert!((cubic_ease_out(0.5) - 0.875).abs() < 1e-6);
        let mut prev = 0.0_f32;
        for i in 1..=100 {
            let v = cubic_ease_out(i as f32 / 100.0);
            assert!(v >= prev && v <= 1.0, "non-monotonic or overshoot at step {i}: {v}");
            prev = v;
        }
    }

    #[test]
    fn quad_ease_in_matches_endpoints_and_curve() {
        assert_eq!(quad_ease_in(0.0), 0.0);
        assert!((quad_ease_in(0.5) - 0.25).abs() < 1e-6);
        assert_eq!(quad_ease_in(1.0), 1.0);
    }

    #[test]
    fn scalar_anim_converges_and_clears_active_flag_for_zero_idle_repaints() {
        let mut anim = ScalarAnim::settled(56.0);
        assert!(!anim.is_animating());

        anim.set_target(276.0, 10.0, 0.26, EaseKind::CubicOut, true);
        assert!(anim.is_animating());

        let (mid, still) = anim.sample(10.13, true);
        assert!(still);
        // Halfway through cubic ease-out: 56 + 220 * 0.875 = 248.5
        assert!((mid - 248.5).abs() < 0.2, "unexpected mid value: {mid}");

        let (done, still_after) = anim.sample(10.26, true);
        assert_eq!(done, 276.0);
        assert!(!still_after, "animation must settle so idle repaints stop");
        assert!(!anim.is_animating());

        // Subsequent idle frames stay settled
        let (later, still_later) = anim.sample(99.0, true);
        assert_eq!(later, 276.0);
        assert!(!still_later);
    }

    #[test]
    fn scalar_anim_low_power_snaps_instantly_in_0ms() {
        let mut anim = ScalarAnim::settled(0.0);
        anim.set_target(1.0, 5.0, 0.22, EaseKind::CubicOut, false);
        assert_eq!(anim.value(), 1.0);
        assert!(!anim.is_animating());

        // Switching to LowPower mid-flight immediately settles to target
        anim.set_target(0.0, 6.0, 0.22, EaseKind::CubicOut, true);
        assert!(anim.is_animating());
        let (snapped, active) = anim.sample(6.05, false);
        assert_eq!(snapped, 0.0);
        assert!(!active);
        assert!(!anim.is_animating());
    }

    #[test]
    fn toast_anim_lifecycle_has_static_hold_and_clean_exit() {
        // Enter (0..160ms): animating
        let s0 = eval_toast_anim(0.08, true);
        assert!(s0.visible && s0.animating);
        assert!(s0.opacity > 0.5 && s0.y_offset < 4.0);

        // Hold (160ms..1760ms): visible, NOT animating (zero 60fps spin during hold!)
        let s_hold = eval_toast_anim(0.50, true);
        assert!(s_hold.visible && !s_hold.animating);
        assert_eq!(s_hold.opacity, 1.0);
        assert_eq!(s_hold.y_offset, 0.0);
        assert!(s_hold.next_wake_sec.is_some());

        // Exit (1760ms..1980ms): animating fade + slide down
        let s_exit = eval_toast_anim(1.85, true);
        assert!(s_exit.visible && s_exit.animating);
        assert!(s_exit.opacity < 1.0 && s_exit.y_offset > 0.0);

        // Done (>= 1980ms): invisible, zero repaints
        let s_done = eval_toast_anim(2.05, true);
        assert!(!s_done.visible && !s_done.animating);
        assert!(s_done.next_wake_sec.is_none());

        // LowPower: no enter/exit animation, static hold then immediate dismiss
        let s_lp = eval_toast_anim(0.05, false);
        assert!(s_lp.visible && !s_lp.animating && s_lp.opacity == 1.0 && s_lp.y_offset == 0.0);
        let s_lp_done = eval_toast_anim(TOAST_HOLD_SEC + 0.01, false);
        assert!(!s_lp_done.visible && !s_lp_done.animating);
    }

    #[test]
    fn pulse_anim_decays_to_zero_and_respects_low_power() {
        let (peak, active) = eval_pulse_anim(0.10, 0.65, true);
        assert!(active && peak > 0.8);
        let (end, active_end) = eval_pulse_anim(0.65, 0.65, true);
        assert_eq!(end, 0.0);
        assert!(!active_end);
        let (lp, lp_active) = eval_pulse_anim(0.10, 0.65, false);
        assert_eq!(lp, 0.0);
        assert!(!lp_active);
    }

    #[test]
    fn lerp_color_preserves_endpoints_and_midpoint() {
        let a = Color32::from_rgba_unmultiplied(0, 100, 200, 255);
        let b = Color32::from_rgba_unmultiplied(100, 200, 100, 255);
        assert_eq!(lerp_color(a, b, 0.0), a);
        assert_eq!(lerp_color(a, b, 1.0), b);
        assert_eq!(
            lerp_color(a, b, 0.5),
            Color32::from_rgba_unmultiplied(50, 150, 150, 255)
        );
    }

    fn new_settled_ctx() -> Context {
        let ctx = Context::default();
        // egui always requests 2 initial bootstrap frames on a brand-new Context.
        for i in 0..3 {
            let mut raw = egui::RawInput::default();
            raw.time = Some(i as f64 * 0.016);
            let mut out = ctx.run_ui(raw, |_| {});
            out.textures_delta.clear();
        }
        ctx
    }

    fn run_frame<R>(ctx: &Context, time_sec: f64, mut f: impl FnMut(&Context) -> R) -> (R, bool) {
        let mut raw = egui::RawInput::default();
        raw.time = Some(time_sec);
        let mut res = None;
        let mut out = ctx.run_ui(raw, |ui| {
            res = Some(f(ui.ctx()));
        });
        out.textures_delta.clear();
        let immediate_repaint = out
            .viewport_output
            .values()
            .any(|v| v.repaint_delay.is_zero());
        (res.expect("closure executed"), immediate_repaint)
    }

    #[test]
    fn ctx_segment_pill_slides_in_standard_and_settles_with_zero_idle_repaints() {
        let ctx = new_settled_ctx();
        set_animations_enabled(&ctx, true);
        let id = Id::NULL.with("test_seg_pill");

        // Frame 0: initial mount snaps silently without requesting repaint
        let ((x0, w0), rep0) = run_frame(&ctx, 1.0, |c| animate_segment_pill(c, id, 0, 0.0, 80.0));
        assert_eq!((x0, w0), (0.0, 80.0));
        assert!(!rep0, "initial mount must not trigger bogus slide animation");

        // Frame 1: switch to segment 2 -> starts sliding smoothly
        let ((x1, _), rep1) =
            run_frame(&ctx, 1.05, |c| animate_segment_pill(c, id, 2, 160.0, 90.0));
        assert_eq!(x1, 0.0);
        assert!(rep1, "active slide should request repaint");

        // Frame 2: midpoint (+110ms) -> cubic ease-out ~87.5% of travel
        let ((x2, w2), rep2) =
            run_frame(&ctx, 1.16, |c| animate_segment_pill(c, id, 2, 160.0, 90.0));
        assert!(x2 > 130.0 && x2 < 160.0, "expected cubic mid x, got {x2}");
        assert!(w2 > 87.0 && w2 < 90.0, "expected cubic mid w, got {w2}");
        assert!(rep2);

        // Frame 3: settled (>= 220ms) -> exact target; Frame 4 (after egui's 1-frame repaint follow-up) -> ZERO repaint requests!
        let ((x3, w3), _) =
            run_frame(&ctx, 1.30, |c| animate_segment_pill(c, id, 2, 160.0, 90.0));
        assert_eq!((x3, w3), (160.0, 90.0));
        let ((x4, w4), rep4) =
            run_frame(&ctx, 1.35, |c| animate_segment_pill(c, id, 2, 160.0, 90.0));
        assert_eq!((x4, w4), (160.0, 90.0));
        assert!(!rep4, "settled pill must stop requesting repaints");
    }

    #[test]
    fn ctx_segment_pill_snaps_instantly_in_low_power_mode() {
        let ctx = new_settled_ctx();
        set_animations_enabled(&ctx, false);
        let id = Id::NULL.with("test_seg_pill_lp");

        let ((x0, _), rep0) = run_frame(&ctx, 1.0, |c| animate_segment_pill(c, id, 0, 0.0, 75.0));
        assert_eq!(x0, 0.0);
        assert!(!rep0);

        // LowPower snaps in 0ms on the very frame selection changes
        let ((x1, w1), rep1) =
            run_frame(&ctx, 1.02, |c| animate_segment_pill(c, id, 3, 225.0, 82.0));
        assert_eq!((x1, w1), (225.0, 82.0));
        assert!(!rep1, "LowPower must never request animation repaints");
    }

    #[test]
    fn ctx_entrance_replays_after_closed_frame_gap_and_settles_cleanly() {
        let ctx = new_settled_ctx();
        set_animations_enabled(&ctx, true);
        let id = Id::NULL.with("test_flyout_ent");

        // Open on frame 1
        let ((op0, y0), rep0) =
            run_frame(&ctx, 2.0, |c| animate_entrance(c, id, true, -6.0, 0.14, 0.16));
        assert_eq!(op0, 0.0);
        assert_eq!(y0, -6.0);
        assert!(rep0);

        // Settled by +200ms -> full opacity, 0 offset; follow-up idle frame has zero repaints
        let ((op1, y1), _) =
            run_frame(&ctx, 2.20, |c| animate_entrance(c, id, true, -6.0, 0.14, 0.16));
        assert_eq!((op1, y1), (1.0, 0.0));
        let ((op1b, y1b), rep1b) =
            run_frame(&ctx, 2.24, |c| animate_entrance(c, id, true, -6.0, 0.14, 0.16));
        assert_eq!((op1b, y1b), (1.0, 0.0));
        assert!(!rep1b);

        // Skip 2 closed frames (flyout not drawn)
        let (_, _) = run_frame(&ctx, 2.28, |_| ());
        let (_, _) = run_frame(&ctx, 2.32, |_| ());

        // Reopen -> automatically replays entrance from 0 / -6px!
        let ((op2, y2), rep2) =
            run_frame(&ctx, 2.36, |c| animate_entrance(c, id, true, -6.0, 0.14, 0.16));
        assert_eq!(op2, 0.0);
        assert_eq!(y2, -6.0);
        assert!(rep2);

        // LowPower snaps immediately to (1.0, 0.0) and stops requesting repaints
        set_animations_enabled(&ctx, false);
        let ((op3, y3), _) =
            run_frame(&ctx, 2.40, |c| animate_entrance(c, id, true, -6.0, 0.14, 0.16));
        assert_eq!((op3, y3), (1.0, 0.0));
        let ((op4, y4), rep4) =
            run_frame(&ctx, 2.44, |c| animate_entrance(c, id, true, -6.0, 0.14, 0.16));
        assert_eq!((op4, y4), (1.0, 0.0));
        assert!(!rep4);
    }

    #[test]
    fn ctx_directional_view_switch_tracks_left_right_direction_and_low_power() {
        let ctx = new_settled_ctx();
        set_animations_enabled(&ctx, true);
        let id = Id::NULL.with("test_view_dir");

        // Initial view 0 -> settled
        let ((dx0, op0, a0), rep0) =
            run_frame(&ctx, 3.0, |c| animate_directional_switch(c, id, 0, 80.0, 0.20, 0.18));
        assert_eq!((dx0, op0, a0), (0.0, 1.0, false));
        assert!(!rep0);

        // Switch 0 -> 2 (forward) starts from +80px
        let ((dx1, op1, a1), rep1) =
            run_frame(&ctx, 3.05, |c| animate_directional_switch(c, id, 2, 80.0, 0.20, 0.18));
        assert_eq!(dx1, 80.0);
        assert!(op1 < 0.5 && a1 && rep1);

        // Switch 2 -> 1 (backward) starts from -80px
        let ((dx2, _, a2), rep2) =
            run_frame(&ctx, 3.10, |c| animate_directional_switch(c, id, 1, 80.0, 0.20, 0.18));
        assert_eq!(dx2, -80.0);
        assert!(a2 && rep2);

        // Settle after 250ms -> (0.0, 1.0, false); idle follow-up frame has zero repaints
        let ((dx3, op3, a3), _) =
            run_frame(&ctx, 3.35, |c| animate_directional_switch(c, id, 1, 80.0, 0.20, 0.18));
        assert_eq!((dx3, op3, a3), (0.0, 1.0, false));
        let ((dx3b, op3b, a3b), rep3b) =
            run_frame(&ctx, 3.40, |c| animate_directional_switch(c, id, 1, 80.0, 0.20, 0.18));
        assert_eq!((dx3b, op3b, a3b), (0.0, 1.0, false));
        assert!(!rep3b);

        // LowPower -> 0ms snap with zero repaints
        set_animations_enabled(&ctx, false);
        let ((dx4, op4, a4), rep4) =
            run_frame(&ctx, 3.45, |c| animate_directional_switch(c, id, 4, 80.0, 0.20, 0.18));
        assert_eq!((dx4, op4, a4), (0.0, 1.0, false));
        assert!(!rep4);
    }

    #[test]
    fn ctx_bool_switch_no_first_frame_bounce_and_pulse_settles() {
        let ctx = new_settled_ctx();
        set_animations_enabled(&ctx, true);
        let sw_id = Id::NULL.with("test_sw");

        // Starts ON: first frame must snap straight to 1.0 (zero bogus toggle-in)
        let (v0, rep0) = run_frame(&ctx, 4.0, |c| animate_bool_cubic(c, sw_id, true, 0.18, 0.16));
        assert_eq!(v0, 1.0);
        assert!(!rep0);

        // Toggle OFF -> animates smoothly and stops repainting after 160ms
        let (v1, rep1) = run_frame(&ctx, 4.02, |c| animate_bool_cubic(c, sw_id, false, 0.18, 0.16));
        assert_eq!(v1, 1.0);
        assert!(rep1);
        let (v2, _) = run_frame(&ctx, 4.25, |c| animate_bool_cubic(c, sw_id, false, 0.18, 0.16));
        assert_eq!(v2, 0.0);
        let (v2b, rep2b) = run_frame(&ctx, 4.30, |c| animate_bool_cubic(c, sw_id, false, 0.18, 0.16));
        assert_eq!(v2b, 0.0);
        assert!(!rep2b);

        // Pulse sequence settles cleanly
        let p_id = Id::NULL.with("test_pulse");
        let (p0, pr0) = run_frame(&ctx, 5.0, |c| animate_pulse_seq(c, p_id, 0, 0.65));
        assert_eq!(p0, 0.0);
        assert!(!pr0);
        let (p1, pr1) = run_frame(&ctx, 5.05, |c| animate_pulse_seq(c, p_id, 1, 0.65));
        assert_eq!(p1, 0.0);
        assert!(pr1);
        let (p2, pr2) = run_frame(&ctx, 5.15, |c| animate_pulse_seq(c, p_id, 1, 0.65));
        assert!(p2 > 0.7 && pr2);
        let (p3, _) = run_frame(&ctx, 5.80, |c| animate_pulse_seq(c, p_id, 1, 0.65));
        assert_eq!(p3, 0.0);
        let (p4, pr4) = run_frame(&ctx, 5.85, |c| animate_pulse_seq(c, p_id, 1, 0.65));
        assert_eq!(p4, 0.0);
        assert!(!pr4);
    }

    #[test]
    fn non_finite_inputs_snap_safely_without_nan_propagation_or_repaint_spin() {
        assert_eq!(cubic_ease_out(f32::NAN), 1.0);
        assert_eq!(cubic_ease_out(f32::INFINITY), 1.0);
        assert_eq!(quad_ease_in(f32::NAN), 1.0);
        assert_eq!(lerp_f32(10.0, 20.0, f32::NAN), 20.0);
        assert_eq!(lerp_f32(f32::NAN, 20.0, 0.5), 20.0);
        assert_eq!(lerp_f32(f32::NAN, f32::INFINITY, 0.5), 0.0);

        let mut anim = ScalarAnim::started(0.0, f32::NAN, 1.0, 0.2, EaseKind::CubicOut, true);
        assert_eq!(anim.value(), 0.0);
        assert!(!anim.is_animating());

        anim.set_target(100.0, 2.0, f32::NAN, EaseKind::CubicOut, true);
        assert_eq!(anim.value(), 100.0);
        assert!(!anim.is_animating());

        anim.set_target(200.0, 3.0, 0.2, EaseKind::CubicOut, true);
        let (v, still) = anim.sample(f64::NAN, true);
        assert_eq!(v, 200.0);
        assert!(!still);

        let toast_nan = eval_toast_anim(f32::NAN, true);
        assert!(!toast_nan.visible && !toast_nan.animating);
        let (pulse_nan, p_act) = eval_pulse_anim(f32::NAN, 0.5, true);
        assert_eq!(pulse_nan, 0.0);
        assert!(!p_act);
    }
}
