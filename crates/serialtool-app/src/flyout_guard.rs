//! Deterministic flyout mutual-exclusion & toggle state machine (`FlyoutController`).
//!
//! Covers all 12 `PopupToggleGuardTests` behaviors cleanly in `egui 0.38`:
//! - Single active top-level flyout (`Palette` / `Update` / `Support`) — opening one closes any other.
//! - Clicking the same anchor button while open closes cleanly without reopening on release.
//! - Clicking a different anchor while open swaps directly to the new flyout in one click.
//! - Nested popups (e.g., `PaletteFlyout` custom font size selector or `InlineBaudComboBox`)
//!   coordinate cleanly with parent dismissal, Escape, outside clicks, and drag-off cancellation.

use serialtool_ui::ActiveFlyout;

/// Anchor identity for deterministic toggle & multi-anchor switching.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FlyoutAnchor {
    Palette,
    Update,
    Support,
    BaudDropdown,
    ColorPicker(usize),
    FontSizeMenu,
}

/// Deterministic flyout toggle & mutual-exclusion controller.
#[derive(Debug, Clone)]
pub struct FlyoutController {
    active_flyout: ActiveFlyout,
    active_anchor: Option<FlyoutAnchor>,
    suppressed_anchor: Option<FlyoutAnchor>,
    pointer_down_on_anchor: Option<FlyoutAnchor>,
    nested_font_menu_open: bool,
    baud_dropdown_open: bool,
    color_popover_anchor: Option<usize>,
}

impl Default for FlyoutController {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(dead_code)]
impl FlyoutController {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            active_flyout: ActiveFlyout::None,
            active_anchor: None,
            suppressed_anchor: None,
            pointer_down_on_anchor: None,
            nested_font_menu_open: false,
            baud_dropdown_open: false,
            color_popover_anchor: None,
        }
    }

    #[must_use]
    pub const fn active_flyout(&self) -> ActiveFlyout {
        self.active_flyout
    }

    #[must_use]
    pub const fn active_anchor(&self) -> Option<FlyoutAnchor> {
        self.active_anchor
    }

    #[must_use]
    pub const fn has_pending_suppression(&self) -> bool {
        self.suppressed_anchor.is_some()
    }

    #[must_use]
    pub const fn is_nested_font_menu_open(&self) -> bool {
        self.nested_font_menu_open
    }

    #[must_use]
    pub const fn is_baud_dropdown_open(&self) -> bool {
        self.baud_dropdown_open
    }

    #[must_use]
    pub const fn active_color_popover(&self) -> Option<usize> {
        self.color_popover_anchor
    }

    /// Directly set the active top-level flyout (e.g. automated QA runner or programmatic navigation).
    pub fn set_active_flyout(&mut self, flyout: ActiveFlyout) {
        self.suppressed_anchor = None;
        self.pointer_down_on_anchor = None;
        if flyout != ActiveFlyout::Palette {
            self.nested_font_menu_open = false;
        }
        self.active_flyout = flyout;
        self.active_anchor = match flyout {
            ActiveFlyout::None => None,
            ActiveFlyout::Palette => Some(FlyoutAnchor::Palette),
            ActiveFlyout::Update => Some(FlyoutAnchor::Update),
            ActiveFlyout::Support => Some(FlyoutAnchor::Support),
        };
    }

    /// Notify pointer-down before click dispatch: if an open flyout is passively dismissed
    /// by clicking its own anchor, suppress immediate reopen on the matching release/click.
    pub fn on_pointer_down(&mut self, over_anchor: Option<FlyoutAnchor>) {
        // Any fresh pointer-down clears stale suppression (e.g. mouse-up lost outside window)
        self.suppressed_anchor = None;
        self.pointer_down_on_anchor = over_anchor;

        if let Some(anchor) = over_anchor
            && self.is_anchor_currently_open(anchor)
        {
            self.close_anchor_passively(anchor);
            self.suppressed_anchor = Some(anchor);
        }
    }

    /// Notify pointer-up completion: clears drag-off / abandoned press suppression cleanly
    /// so the next click is never swallowed.
    pub fn on_pointer_up_completed(&mut self) {
        self.pointer_down_on_anchor = None;
        self.suppressed_anchor = None;
    }

    /// Handle click on a top-level title-bar flyout button (`Palette` / `Update` / `Support`).
    /// Returns the resulting active flyout.
    pub fn toggle_top_flyout(&mut self, target: ActiveFlyout) -> ActiveFlyout {
        let anchor = match target {
            ActiveFlyout::None => {
                self.close_all();
                return ActiveFlyout::None;
            }
            ActiveFlyout::Palette => FlyoutAnchor::Palette,
            ActiveFlyout::Update => FlyoutAnchor::Update,
            ActiveFlyout::Support => FlyoutAnchor::Support,
        };

        if self.suppressed_anchor == Some(anchor) {
            self.suppressed_anchor = None;
            return self.active_flyout;
        }

        if self.active_flyout == target {
            self.close_all();
        } else {
            self.close_all();
            self.active_flyout = target;
            self.active_anchor = Some(anchor);
        }
        self.active_flyout
    }

    /// Toggle the nested font size menu inside `PaletteFlyout` without dismissing `PaletteFlyout`.
    pub fn toggle_nested_font_menu(&mut self) -> bool {
        if self.suppressed_anchor == Some(FlyoutAnchor::FontSizeMenu) {
            self.suppressed_anchor = None;
            return self.nested_font_menu_open;
        }
        if self.active_flyout != ActiveFlyout::Palette {
            self.nested_font_menu_open = false;
            return false;
        }
        self.nested_font_menu_open = !self.nested_font_menu_open;
        self.nested_font_menu_open
    }

    /// Toggle `InlineBaudComboBox` dropdown deterministically.
    pub fn toggle_baud_dropdown(&mut self) -> bool {
        if self.suppressed_anchor == Some(FlyoutAnchor::BaudDropdown) {
            self.suppressed_anchor = None;
            return self.baud_dropdown_open;
        }
        self.baud_dropdown_open = !self.baud_dropdown_open;
        self.baud_dropdown_open
    }

    /// Multi-anchor color popover toggle: clicking the same anchor closes; clicking a different
    /// anchor switches directly in a single click.
    pub fn toggle_color_popover(&mut self, token_idx: usize) -> Option<usize> {
        let anchor = FlyoutAnchor::ColorPicker(token_idx);
        if self.suppressed_anchor == Some(anchor) {
            self.suppressed_anchor = None;
            return self.color_popover_anchor;
        }
        if self.color_popover_anchor == Some(token_idx) {
            self.color_popover_anchor = None;
        } else {
            self.color_popover_anchor = Some(token_idx);
        }
        self.color_popover_anchor
    }

    /// Dismiss active flyout/popup when pressing Escape (nested menu closes first before parent!).
    pub fn on_escape(&mut self) -> bool {
        if self.nested_font_menu_open {
            self.nested_font_menu_open = false;
            return true;
        }
        if self.baud_dropdown_open {
            self.baud_dropdown_open = false;
            return true;
        }
        if self.color_popover_anchor.is_some() {
            self.color_popover_anchor = None;
            return true;
        }
        if self.active_flyout != ActiveFlyout::None {
            self.close_all();
            return true;
        }
        false
    }

    /// Dismiss open top-level flyout when clicking outside both the flyout rect and title-bar anchor rects.
    pub fn on_click_outside(&mut self) {
        self.suppressed_anchor = None;
        self.nested_font_menu_open = false;
        self.baud_dropdown_open = false;
        self.color_popover_anchor = None;
        self.active_flyout = ActiveFlyout::None;
        self.active_anchor = None;
    }

    /// Programmatic close of everything without suppressing the next click.
    pub fn close_all(&mut self) {
        self.suppressed_anchor = None;
        self.pointer_down_on_anchor = None;
        self.nested_font_menu_open = false;
        self.baud_dropdown_open = false;
        self.color_popover_anchor = None;
        self.active_flyout = ActiveFlyout::None;
        self.active_anchor = None;
    }

    fn is_anchor_currently_open(&self, anchor: FlyoutAnchor) -> bool {
        match anchor {
            FlyoutAnchor::Palette => self.active_flyout == ActiveFlyout::Palette,
            FlyoutAnchor::Update => self.active_flyout == ActiveFlyout::Update,
            FlyoutAnchor::Support => self.active_flyout == ActiveFlyout::Support,
            FlyoutAnchor::BaudDropdown => self.baud_dropdown_open,
            FlyoutAnchor::FontSizeMenu => self.nested_font_menu_open,
            FlyoutAnchor::ColorPicker(idx) => self.color_popover_anchor == Some(idx),
        }
    }

    fn close_anchor_passively(&mut self, anchor: FlyoutAnchor) {
        match anchor {
            FlyoutAnchor::Palette | FlyoutAnchor::Update | FlyoutAnchor::Support => {
                self.nested_font_menu_open = false;
                self.active_flyout = ActiveFlyout::None;
                self.active_anchor = None;
            }
            FlyoutAnchor::BaudDropdown => {
                self.baud_dropdown_open = false;
            }
            FlyoutAnchor::FontSizeMenu => {
                self.nested_font_menu_open = false;
            }
            FlyoutAnchor::ColorPicker(_) => {
                self.color_popover_anchor = None;
            }
        }
    }
}
