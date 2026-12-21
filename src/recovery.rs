//! Remember the exact serial device held by an interrupted session.
use anyhow::{Result, ensure};
use std::{fs, os::windows::process::CommandExt, path::PathBuf, process::Command};
use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_HIDE};
use winreg::{RegKey, enums::*};

fn instance(port: &str, vid: u16, pid: u16) -> Option<String> {
    let root = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Enum\USB")
        .ok()?;
    let prefix = format!("VID_{vid:04X}&PID_{pid:04X}");
    for model in root.enum_keys().flatten().filter(|s| {
        s.eq_ignore_ascii_case(&prefix) || s.to_uppercase().starts_with(&format!("{prefix}&"))
    }) {
        let Ok(model_key) = root.open_subkey(&model) else {
            continue;
        };
        for serial in model_key.enum_keys().flatten() {
            let Ok(params) = model_key.open_subkey(format!(r"{serial}\Device Parameters")) else {
                continue;
            };
            if params
                .get_value::<String, _>("PortName")
                .is_ok_and(|p| p.eq_ignore_ascii_case(port))
            {
                return Some(format!(r"USB\{model}\{serial}"));
            }
        }
    }
    None
}

pub struct Recovery {
    file: PathBuf,
    previous: Option<String>,
    pub manual: bool,
}
impl Recovery {
    pub fn new(profile: &crate::model::Profile) -> Self {
        let root = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("RustyPanel");
        let _ = fs::create_dir_all(&root);
        let file = root.join(match profile.pid {
            None => "active-serial-device".into(),
            Some(pid) => format!("active-serial-{:04x}-{pid:04x}", profile.vid),
        });
        Self {
            previous: fs::read_to_string(&file).ok(),
            file,
            manual: false,
        }
    }
    pub fn opened(&mut self, port: &str, vid: u16, pid: u16) {
        self.manual = false;
        self.previous = None;
        if let Some(id) = instance(port, vid, pid) {
            let _ = fs::write(&self.file, id);
        }
    }
    pub fn clean(&self) {
        let _ = fs::remove_file(&self.file);
    }
    pub fn recover(&mut self, port: &str, vid: u16, pid: u16) -> Result<Option<String>> {
        if self.previous.is_none() && !self.manual {
            return Ok(None);
        }
        let Some(id) = instance(port, vid, pid) else {
            return Ok(None);
        };
        let manual = std::mem::take(&mut self.manual);
        if !manual && self.previous.as_deref() != Some(id.as_str()) {
            return Ok(None);
        }
        self.previous = None;
        ensure!(!id.contains('"'), "Invalid USB instance name");
        let bin = PathBuf::from(
            std::env::var_os("SystemRoot")
                .ok_or_else(|| anyhow::anyhow!("Missing Windows folder"))?,
        )
        .join("System32/pnputil.exe");
        if manual {
            use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
            let exe: Vec<_> = bin.as_os_str().encode_wide().chain([0]).collect();
            let args: Vec<_> = format!("/restart-device \"{id}\"")
                .encode_utf16()
                .chain([0])
                .collect();
            let result = unsafe {
                ShellExecuteW(
                    null_mut(),
                    windows_sys::core::w!("runas"),
                    exe.as_ptr(),
                    args.as_ptr(),
                    std::ptr::null(),
                    SW_HIDE,
                )
            };
            ensure!(
                result as usize > 32,
                "Windows declined the device restart ({})",
                result as usize
            );
            return Ok(Some("LCD restart requested".into()));
        }
        let status = Command::new(bin)
            .args(["/restart-device", &id])
            .creation_flags(0x08000000)
            .status()?;
        Ok(Some(
            if status.success() {
                "LCD restarted after interrupted session"
            } else {
                "Select Reconnect to restart the LCD with Windows permission"
            }
            .into(),
        ))
    }
}
