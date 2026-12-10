//! Windows' own Snap-group membership through the internal WinRT
//! `TaskGroupDataModel`. This is the source the shell itself uses, so it knows
//! the real group even after a window was resized or a layout was broken.
//!
//! Undocumented ABI, verified against the C++/WinRT wrappers in
//! twinui.pcshell.dll: `get_Current` is vtable slot 6 and
//! `TryFindGroupWithWindow` is slot 9. combase.dll is loaded dynamically, so
//! the project does not need a WinRT link dependency. If activation fails (for
//! example on a future Windows build), callers fall back to geometry.

use std::ffi::c_void;
use std::io::Write;
use std::ptr::null_mut;
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

fn snap_log(line: &str) {
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(std::env::temp_dir().join("alttabhere-snap.txt"))
    {
        let _ = writeln!(file, "{line}");
    }
}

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

type RoGetActivationFactoryFn =
    unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32;
type WindowsCreateStringFn =
    unsafe extern "system" fn(*const u16, u32, *mut *mut c_void) -> i32;
type WindowsDeleteStringFn = unsafe extern "system" fn(*mut c_void) -> i32;
type GetCurrentFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
type TryFindGroupFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

unsafe fn vtable(object: *mut c_void) -> *const usize {
    *(object as *mut *const usize)
}

unsafe fn release(object: *mut c_void) {
    if object.is_null() {
        return;
    }
    let vtbl = vtable(object);
    let release_fn: ReleaseFn = std::mem::transmute(*vtbl.add(2));
    release_fn(object);
}

pub unsafe fn release_group(group: *mut c_void) {
    release(group);
}

pub struct SnapGroups {
    statics: *mut c_void,
    model: *mut c_void,
}

impl SnapGroups {
    pub fn new() -> Option<Self> {
        let _ = std::fs::write(std::env::temp_dir().join("alttabhere-snap.txt"), b"");
        unsafe {
            let module_name: Vec<u16> = "combase.dll\0".encode_utf16().collect();
            let module = GetModuleHandleW(module_name.as_ptr());
            snap_log(&format!("module={module:?}"));
            if module.is_null() {
                return None;
            }

            let ro_raw = GetProcAddress(module, b"RoGetActivationFactory\0".as_ptr());
            let create_raw = GetProcAddress(module, b"WindowsCreateString\0".as_ptr());
            let delete_raw = GetProcAddress(module, b"WindowsDeleteString\0".as_ptr());
            snap_log(&format!(
                "procs ro={ro_raw:?} create={create_raw:?} delete={delete_raw:?}"
            ));
            if ro_raw.is_null() || create_raw.is_null() || delete_raw.is_null() {
                return None;
            }
            let ro_get: RoGetActivationFactoryFn = std::mem::transmute(ro_raw);
            let create: WindowsCreateStringFn = std::mem::transmute(create_raw);
            let delete: WindowsDeleteStringFn = std::mem::transmute(delete_raw);

            let name: Vec<u16> = CLASS_NAME.encode_utf16().collect();
            let mut class: *mut c_void = null_mut();
            let create_hr = create(name.as_ptr(), name.len() as u32, &mut class);
            snap_log(&format!("create hr=0x{create_hr:X} class={class:?}"));
            if create_hr < 0 {
                return None;
            }

            let mut statics: *mut c_void = null_mut();
            let hr = ro_get(class, &STATICS_IID, &mut statics);
            let _ = delete(class);
            snap_log(&format!("activation hr=0x{hr:X} statics={statics:?}"));
            if hr < 0 || statics.is_null() {
                return None;
            }

            let vtbl = vtable(statics);
            let get_current: GetCurrentFn = std::mem::transmute(*vtbl.add(6));
            let mut model: *mut c_void = null_mut();
            let hr = get_current(statics, &mut model);
            snap_log(&format!("get_current hr=0x{hr:X} model={model:?}"));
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
            let try_find: TryFindGroupFn = std::mem::transmute(*vtbl.add(9));
            let mut group: *mut c_void = null_mut();
            // The shell API expects the low 32 bits of the window handle.
            let window_id = hwnd.0 as usize as u32;
            let hr = try_find(self.model, window_id, &mut group);
            snap_log(&format!(
                "try_find hwnd=0x{window_id:X} hr=0x{hr:X} group={group:?}"
            ));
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

struct Request {
    windows: Vec<usize>,
    reply: Sender<Vec<Option<usize>>>,
}

/// Owns the WinRT model on a dedicated MTA thread. The shell's task-group model
/// is not available to an STA UI thread (`get_Current` returns E_NOINTERFACE),
/// but it works from an MTA worker, exactly like the old Windhawk cache thread.
pub struct SnapGroupService {
    tx: Sender<Request>,
}

impl SnapGroupService {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel::<Request>();
        thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let snap = SnapGroups::new();
            let mut previous: Vec<*mut c_void> = Vec::new();

            while let Ok(request) = rx.recv() {
                for group in previous.drain(..) {
                    unsafe { release_group(group) };
                }
                let mut keys = Vec::with_capacity(request.windows.len());
                if let Some(snap) = &snap {
                    for id in request.windows {
                        let hwnd = HWND(id as *mut c_void);
                        match snap.group_for(hwnd) {
                            Some(group) => {
                                keys.push(Some(group as usize));
                                previous.push(group);
                            }
                            None => keys.push(None),
                        }
                    }
                } else {
                    keys.resize(request.windows.len(), None);
                }
                let _ = request.reply.send(keys);
            }

            for group in previous.drain(..) {
                unsafe { release_group(group) };
            }
            unsafe {
                CoUninitialize();
            }
        });
        Self { tx }
    }

    fn query(&self, windows: &[HWND]) -> Option<Vec<Option<usize>>> {
        let (reply, response) = mpsc::channel();
        let request = Request {
            windows: windows.iter().map(|hwnd| hwnd.0 as usize).collect(),
            reply,
        };
        self.tx.send(request).ok()?;
        response.recv_timeout(Duration::from_millis(500)).ok()
    }
}

static SERVICE: OnceLock<Mutex<SnapGroupService>> = OnceLock::new();

/// Returns one Snap-group key per window, or None if the model is unavailable.
pub fn groups_for(windows: &[HWND]) -> Option<Vec<Option<usize>>> {
    let service = SERVICE.get_or_init(|| Mutex::new(SnapGroupService::new()));
    let service = service.lock().ok()?;
    service.query(windows)
}
