//! Windows-specific platform integrations (SetupAPI, ConPTY, DWM, WndProc subclassing).

pub mod conpty;
pub mod dialogs;
pub mod dwm;
pub mod serial_enum;
pub mod wndproc;
