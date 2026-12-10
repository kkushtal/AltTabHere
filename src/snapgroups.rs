//! Windows' own Snap-group membership through the internal WinRT
//! `TaskGroupDataModel`. This is the source the shell itself uses, so it knows
//! the real group even after a window was resized or a layout was broken.
//!
//! Undocumented ABI, verified against the C++/WinRT wrappers in
//! twinui.pcshell.dll: `get_Current` is vtable slot 6 and
//! `TryFindGroupWithWindow` is slot 9. If activation fails (for example on a
//! future Windows build), callers fall back to geometry.

use std::ffi::c_void;
use std::ptr::null_mut;

use windows::core::{IInspectable, Result, HSTRING};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::RoGetActivationFactory;

#[windows::core::interface("B9215ACB-5441-5728-9303-EDA3F49683E6")]
unsafe trait ITaskGroupDataModelStatics: IInspectable {
    unsafe fn Current(&self) -> Result<IInspectable>;
}

const CLASS_NAME: &str = "Windows.Internal.Shell.TaskGroups.TaskGroupDataModel";

pub struct SnapGroups {
    #[allow(dead_code)]
    statics: ITaskGroupDataModelStatics,
    model: IInspectable,
}

impl SnapGroups {
    pub fn new() -> Option<Self> {
        let statics: ITaskGroupDataModelStatics =
            unsafe { RoGetActivationFactory(&HSTRING::from(CLASS_NAME)) }.ok()?;
        let model = unsafe { statics.Current() }.ok()?;
        Some(Self { statics, model })
    }

    /// Returns the Snap group the window belongs to, or None for a lone window.
    pub fn group_for(&self, hwnd: HWND) -> Option<IInspectable> {
        unsafe {
            let raw = self.model.as_raw();
            let vtbl = *(raw as *mut *const usize);
            let try_find: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(*vtbl.add(9));
            let mut group: *mut c_void = null_mut();
            // The shell API expects the low 32 bits of the window handle.
            let window_id = hwnd.0 as usize as u32;
            let hr = try_find(raw, window_id, &mut group);
            if hr < 0 || group.is_null() {
                None
            } else {
                Some(IInspectable::from_raw(group))
            }
        }
    }
}
