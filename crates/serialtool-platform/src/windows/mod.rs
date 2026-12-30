//! Windows-specific platform integrations (SetupAPI, ConPTY, DWM, WndProc subclassing).

pub mod conpty;
pub mod dialogs;
pub mod dwm;
pub mod serial_enum;
pub mod wndproc;

/// Commit a completely written sibling while retaining the destination's Windows
/// metadata and ACL. A failed replacement must never fall back to truncation.
pub fn replace_document(target: &std::path::Path, staged: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_NORMAL, REPLACE_FILE_FLAGS, ReplaceFileW, SetFileAttributesW,
    };
    use windows::core::PCWSTR;
    let wide = |p: &std::path::Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (old, new) = (wide(target), wide(staged));
    // SAFETY: both NUL-terminated buffers live until both calls complete.
    unsafe {
        SetFileAttributesW(PCWSTR(new.as_ptr()), FILE_ATTRIBUTE_NORMAL)?;
        ReplaceFileW(
            PCWSTR(old.as_ptr()), PCWSTR(new.as_ptr()), PCWSTR::null(),
            REPLACE_FILE_FLAGS(0), None, None,
        )?;
    }
    Ok(())
}
