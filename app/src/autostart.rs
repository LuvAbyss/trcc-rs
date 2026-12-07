//! Start with Windows, as the original's `TRCCAppStartup`: a Task Scheduler logon task, so the
//! admin app starts elevated without a UAC prompt. It runs `trcc.exe --tray`.

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

const TASK: &str = "trcc-rs";
const NO_WINDOW: u32 = 0x0800_0000;

fn schtasks(args: &[&str]) -> Result<(), String> {
    let out = Command::new("schtasks.exe")
        .args(args)
        .creation_flags(NO_WINDOW)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub fn enabled() -> bool {
    schtasks(&["/query", "/tn", TASK]).is_ok()
}

/// Adds or removes the task. Adding needs admin rights (the release build has them).
pub fn set(on: bool) -> Result<(), String> {
    if !on {
        return schtasks(&["/delete", "/tn", TASK, "/f"]);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let user = format!(
        "{}\\{}",
        std::env::var("USERDOMAIN").unwrap_or_default(),
        std::env::var("USERNAME").unwrap_or_default()
    );
    let xml = task_xml(&exe.to_string_lossy(), &user);
    let file = std::env::temp_dir().join("trcc-rs-task.xml");
    // schtasks reads the XML as UTF-16 with a BOM
    let bytes: Vec<u8> = [0xFEFFu16].into_iter().chain(xml.encode_utf16()).flat_map(u16::to_le_bytes).collect();
    std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
    let r = schtasks(&["/create", "/tn", TASK, "/xml", &file.to_string_lossy(), "/f"]);
    let _ = std::fs::remove_file(&file);
    r
}

/// Re-points an existing task at this exe, in case it was moved since.
pub fn refresh() {
    if enabled() {
        if let Err(e) = set(true) {
            log::warn!("autostart: cannot update the task: {e}");
        }
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Logon task for `user`: elevated, no time limit, also on battery, normal priority (4; the
/// default 7 is below normal).
fn task_xml(exe: &str, user: &str) -> String {
    let (exe, user) = (escape(exe), escape(user));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts TRCC (trcc-rs) in the tray at sign-in.</Description></RegistrationInfo>
  <Triggers>
    <LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId><Delay>PT5S</Delay></LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec><Command>{exe}</Command><Arguments>--tray</Arguments></Exec>
  </Actions>
</Task>"#
    )
}

