//! Starts the app at sign-in through Task Scheduler, the only way to start an administrator
//! app without a prompt.

use windows::core::{Interface, Result, BSTR, PWSTR};
use windows::Win32::Foundation::{E_ACCESSDENIED, VARIANT_FALSE};
use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameSamCompatible};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

const TASK_NAME: &str = "AltTabHere";

/// Task Scheduler's scale is 0 to 10; the default 7 would run us below normal priority.
const NORMAL_PRIORITY: i32 = 5;

fn service() -> Result<(ITaskService, ITaskFolder)> {
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let empty = VARIANT::default();
        service.Connect(&empty, &empty, &empty, &empty)?;
        let folder = service.GetFolder(&BSTR::from("\\"))?;
        Ok((service, folder))
    }
}

pub fn is_enabled() -> bool {
    service().is_ok_and(|(_, folder)| unsafe { folder.GetTask(&BSTR::from(TASK_NAME)).is_ok() })
}

/// Only an app in Program Files may start as administrator without a prompt. Anywhere else,
/// another program could replace the exe and gain administrator rights.
pub fn is_allowed() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    unsafe {
        let Ok(folder) = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None) else {
            return false;
        };
        let path = folder.to_string().unwrap_or_default();
        CoTaskMemFree(Some(folder.0 as *const _));
        !path.is_empty() && exe.starts_with(path)
    }
}

fn user_name() -> BSTR {
    let mut buffer = [0u16; 512];
    let mut len = buffer.len() as u32;
    unsafe {
        GetUserNameExW(NameSamCompatible, Some(PWSTR(buffer.as_mut_ptr())), &mut len);
    }
    BSTR::from_wide(&buffer[..buffer.iter().position(|&c| c == 0).unwrap_or(0)])
}

pub fn enable() -> Result<()> {
    if !is_allowed() {
        return Err(E_ACCESSDENIED.into());
    }
    let exe = std::env::current_exe().map_err(windows::core::Error::from)?;
    let user = user_name();
    let (service, folder) = service()?;
    unsafe {
        // Never update a task someone else may have made: its owner could keep control of it.
        let _ = folder.DeleteTask(&BSTR::from(TASK_NAME), 0);
        let task = service.NewTask(0)?;

        let principal = task.Principal()?;
        principal.SetUserId(&user)?;
        principal.SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)?;
        principal.SetRunLevel(TASK_RUNLEVEL_HIGHEST)?;

        let settings = task.Settings()?;
        // The defaults stop the task after three days and on battery power.
        settings.SetExecutionTimeLimit(&BSTR::from("PT0S"))?;
        settings.SetDisallowStartIfOnBatteries(VARIANT_FALSE)?;
        settings.SetStopIfGoingOnBatteries(VARIANT_FALSE)?;
        settings.SetPriority(NORMAL_PRIORITY)?;

        let trigger: ILogonTrigger = task.Triggers()?.Create(TASK_TRIGGER_LOGON)?.cast()?;
        trigger.SetUserId(&user)?;
        let action: IExecAction = task.Actions()?.Create(TASK_ACTION_EXEC)?.cast()?;
        action.SetPath(&BSTR::from(exe.to_string_lossy().as_ref()))?;

        let empty = VARIANT::default();
        folder.RegisterTaskDefinition(
            &BSTR::from(TASK_NAME),
            &task,
            TASK_CREATE.0,
            &empty,
            &empty,
            TASK_LOGON_INTERACTIVE_TOKEN,
            &empty,
        )?;
    }
    Ok(())
}

pub fn disable() -> Result<()> {
    let (_, folder) = service()?;
    unsafe { folder.DeleteTask(&BSTR::from(TASK_NAME), 0) }
}

#[cfg(test)]
mod tests {
    #[test]
    fn autostart_is_refused_outside_program_files() {
        // The test binary runs from the target folder.
        assert!(!super::is_allowed());
    }

    #[test]
    fn user_name_includes_the_domain() {
        assert!(super::user_name().to_string().contains('\\'));
    }
}
