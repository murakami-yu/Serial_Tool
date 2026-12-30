//! The point belongs to this HDROP, not to the next mouse move.
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Component, Path, PathBuf, Prefix},
    sync::{Mutex, OnceLock},
};
use windows::Win32::{
    Foundation::{POINT, WPARAM},
    Storage::FileSystem::GetDriveTypeW,
    UI::Shell::{DragFinish, DragQueryFileW, DragQueryPoint, HDROP},
};

/// Exclude UNC, device namespaces, drive-relative paths and mapped network drives.
pub fn local_disk_path(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(drive) = prefix.kind() else {
        return false;
    };
    let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
    // DRIVE_REMOVABLE, DRIVE_FIXED, DRIVE_CDROM, DRIVE_RAMDISK.
    path.is_absolute()
        && matches!(
            unsafe { GetDriveTypeW(windows::core::PCWSTR(root.as_ptr())) },
            2 | 3 | 5 | 6
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DropArea {
    pub device: u64,
    pub pixels: [i32; 4],
    pub exclude: [i32; 4],
}

impl DropArea {
    pub fn contains(self, x: i32, y: i32) -> bool {
        let [l, t, r, b] = self.pixels;
        let [x0, y0, x1, y1] = self.exclude;
        (l..r).contains(&x)
            && (t..b).contains(&y)
            && !((x0..x1).contains(&x) && (y0..y1).contains(&y))
    }
}

pub struct FileDrop {
    pub area: DropArea,
    pub file: Result<PathBuf, &'static str>,
}

#[derive(Default)]
pub struct FileDrops {
    slot: Mutex<(Option<DropArea>, Option<FileDrop>)>,
    pub repaint: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

struct Received(HDROP);
impl Drop for Received {
    fn drop(&mut self) {
        unsafe { DragFinish(self.0) }
    }
}

impl FileDrops {
    pub fn publish(&self, area: Option<DropArea>) -> Option<FileDrop> {
        let mut slot = self.slot.lock().ok()?;
        slot.0 = area;
        slot.1.take().filter(|d| Some(d.area) == area)
    }

    // Called only by the HWND subclass which owns the message. Do not perform disk I/O here.
    pub(super) unsafe fn receive(&self, param: WPARAM) {
        let handle = Received(HDROP(param.0 as _));
        let mut point = POINT::default();
        if !unsafe { DragQueryPoint(handle.0, &mut point) }.as_bool() {
            return;
        }
        let Some(area) = self.slot.lock().ok().and_then(|s| s.0) else {
            return;
        };
        if !area.contains(point.x, point.y) {
            return;
        }
        let file = if unsafe { DragQueryFileW(handle.0, u32::MAX, None) } != 1 {
            Err("请一次拖入一个日志文件")
        } else {
            let len = unsafe { DragQueryFileW(handle.0, 0, None) };
            let mut name = vec![0; len.min(32767) as usize + 1];
            if len == 0
                || len > 32767
                || unsafe { DragQueryFileW(handle.0, 0, Some(&mut name)) } != len
            {
                Err("无法读取拖入文件，请重新选择")
            } else {
                Ok(PathBuf::from(OsString::from_wide(&name[..len as usize])))
            }
        };
        if let Ok(mut slot) = self.slot.lock() {
            slot.1 = Some(FileDrop { area, file });
        }
        if let Some(wake) = self.repaint.get() {
            wake();
        }
    }
}
