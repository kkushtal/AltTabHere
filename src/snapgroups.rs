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

use windows::Win32::Foundation::HWND;

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const STATICS_IID: Guid = Guid {
    data1: 0xB9215ACB,
    data2: 0x5441,
    data3: 0x5728,
    data4: [0x93, 0x03, 0xED, 0xA3, 0xF4, 0x96, 0x83, 0xE6],
};

const CLASS_NAME: &str = "Windows.Internal.Shell.TaskGroups.TaskGroupDataModel";

#[link(name = "combase")]
extern "system" {
    fn WindowsCreateString(
        source_string: *const u16,
        length: u32,
        string: *mut *mut c_void,
    ) -> i32;
    fn WindowsDeleteString(string: *mut c_void) -> i32;
    fn RoGetActivationFactory(
        class_id: *mut c_void,
        iid: *const Guid,
        factory: *mut *mut c_void,
    ) -> i32;
}

unsafe fn vtable(object: *mut c_void) -> *const usize {
    *(object as *mut *const usize)
}

unsafe fn release(object: *mut c_void) {
    if object.is_null() {
        return;
    }
    let vtbl = vtable(object);
    let release_fn: unsafe extern "system" fn(*mut c_void) -> u32 =
        std::mem::transmute(*vtbl.add(2));
    release_fn(object);
}

/// Releases a group object returned by `group_for`. Each call returns a new
/// reference, so every returned pointer must be released.
pub unsafe fn release_group(group: *mut c_void) {
    release(group);
}

pub struct SnapGroups {
    statics: *mut c_void,
    model: *mut c_void,
}

impl SnapGroups {
    pub fn new() -> Option<Self> {
        unsafe {
            let name: Vec<u16> = CLASS_NAME.encode_utf16().collect();
            let mut class: *mut c_void = null_mut();
            if WindowsCreateString(name.as_ptr(), name.len() as u32, &mut class) < 0 {
                return None;
            }

            let mut statics: *mut c_void = null_mut();
            let hr = RoGetActivationFactory(class, &STATICS_IID, &mut statics);
            let _ = WindowsDeleteString(class);
            if hr < 0 || statics.is_null() {
                return None;
            }

            let vtbl = vtable(statics);
            let get_current: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                std::mem::transmute(*vtbl.add(6));
            let mut model: *mut c_void = null_mut();
            let hr = get_current(statics, &mut model);
            if hr < 0 || model.is_null() {
                release(statics);
                return None;
            }

            Some(Self { statics, model })
        }
    }

    /// Returns the Snap group the window belongs to, or None for a lone window.
    pub fn group_for(&self, hwnd: HWND) -> Option<*mut c_void> {
        unsafe {
            let vtbl = vtable(self.model);
            let try_find: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(*vtbl.add(9));
            let mut group: *mut c_void = null_mut();
            // The shell API expects the low 32 bits of the window handle.
            let window_id = hwnd.0 as usize as u32;
            let hr = try_find(self.model, window_id, &mut group);
            if hr < 0 || group.is_null() {
                None
            } else {
                Some(group)
            }
        }
    }
}

impl Drop for SnapGroups {
    fn drop(&mut self) {
        unsafe {
            release(self.model);
            release(self.statics);
        }
    }
}
