//! Reads the taskbar's own Snap-group labels through UI Automation.
//!
//! Windows 11 taskbar buttons say, for example, "1 running window and 1 group"
//! for an app that participates in a Snap group. This is the same information
//! the user sees, is available to normal apps (unlike the internal
//! TaskGroupDataModel), and lets us avoid inventing groups from geometry:
//! a tiled layout is not necessarily a Windows Snap group.

use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use windows::core::{w, IUnknown};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Descendants};
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;

#[derive(Clone)]
pub struct TaskbarEntry {
    pub id: String,
    pub name: String,
    pub has_group: bool,
}

static ENTRIES: OnceLock<Mutex<Vec<TaskbarEntry>>> = OnceLock::new();
static STARTED: OnceLock<()> = OnceLock::new();

/// Starts the taskbar reader. Call once at startup so the first Alt+Tab
/// already has a snapshot.
pub fn start() {
    STARTED.get_or_init(|| {
        thread::spawn(worker);
    });
}

/// Latest taskbar snapshot. The worker refreshes it once per second; the UI
/// never waits for a cross-process UIA query.
pub fn entries() -> Vec<TaskbarEntry> {
    start();
    ENTRIES
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .map(|entries| entries.clone())
        .unwrap_or_default()
}

fn worker() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let automation: Option<IUIAutomation> = unsafe {
        CoCreateInstance(
            &CUIAutomation,
            None::<&IUnknown>,
            CLSCTX_INPROC_SERVER,
        )
        .ok()
    };

    loop {
        let snapshot = query(automation.as_ref());
        let mut log = String::new();
        match &snapshot {
            Some(entries) => {
                log.push_str(&format!(
                    "automation={} entries={} labels={}\n",
                    automation.is_some(),
                    entries.len(),
                    entries.iter().filter(|entry| entry.has_group).count()
                ));
                for entry in entries {
                    log.push_str(&format!(
                        "id='{}' group={} name='{}'\n",
                        entry.id, entry.has_group, entry.name
                    ));
                }
            }
            None => {
                log.push_str(&format!("automation={} query=FAILED\n", automation.is_some()));
            }
        }
        let _ = std::fs::write(std::env::temp_dir().join("alttabhere-taskbar.txt"), log);

        if let Some(entries) = snapshot {
            if let Ok(mut slot) = ENTRIES.get_or_init(|| Mutex::new(Vec::new())).lock() {
                *slot = entries;
            }
        }
        thread::sleep(Duration::from_millis(1000));
    }
}

fn query(automation: Option<&IUIAutomation>) -> Option<Vec<TaskbarEntry>> {
    let automation = automation?;
    unsafe {
        let hwnd = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
        let tray = automation.ElementFromHandle(hwnd).ok()?;
        let condition = automation.CreateTrueCondition().ok()?;
        let all = tray.FindAll(TreeScope_Descendants, &condition).ok()?;
        let length = all.Length().ok()?;

        let mut entries = Vec::new();
        for index in 0..length {
            let Ok(element) = all.GetElement(index) else {
                continue;
            };
            let id = element
                .CurrentAutomationId()
                .map(|value| value.to_string())
                .unwrap_or_default();
            let name = element
                .CurrentName()
                .map(|value| value.to_string())
                .unwrap_or_default();
            let class = element
                .CurrentClassName()
                .map(|value| value.to_string())
                .unwrap_or_default();

            if !id.starts_with("Appid:") && class != "Taskbar.TaskListButtonAutomationPeer" {
                continue;
            }

            let lower = name.to_lowercase();
            let has_group = lower.contains("групп") || lower.contains("group");
            entries.push(TaskbarEntry {
                id: id.to_lowercase(),
                name: lower,
                has_group,
            });
        }
        Some(entries)
    }
}
