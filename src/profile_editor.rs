//! Modal Win32 editor. Only explicit Save publishes the validated draft.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::model::{Profile, Protocol};
use anyhow::{Result, ensure};
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*,
};
struct Draft {
    profile: Profile,
    ids: Vec<(u16, u16)>,
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
unsafe fn value(h: HWND, id: i32) -> String {
    let mut v = [0u16; 256];
    let n = GetDlgItemTextW(h, id, v.as_mut_ptr(), 256);
    String::from_utf16_lossy(&v[..n as usize])
}
unsafe fn set(h: HWND, id: i32, s: &str) {
    SetDlgItemTextW(h, id, wide(s).as_ptr());
}
unsafe fn combo(h: HWND, id: i32, items: &[&str], current: usize) {
    for s in items {
        SendDlgItemMessageW(h, id, CB_ADDSTRING, 0, wide(s).as_ptr() as isize);
    }
    SendDlgItemMessageW(h, id, CB_SETCURSEL, current, 0);
}
unsafe extern "system" fn dialog(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    if msg == WM_INITDIALOG {
        SetWindowLongPtrW(h, GWLP_USERDATA, l);
        let draft = &*(l as *const Draft);
        let p = &draft.profile;
        set(h, 101, &p.name);
        set(h, 102, &format!("{:04X}", p.vid));
        set(
            h,
            103,
            &p.pid.map(|v| format!("{v:04X}")).unwrap_or_default(),
        );
        set(h, 105, &p.width.to_string());
        set(h, 106, &p.height.to_string());
        combo(
            h,
            104,
            &["LOVINGCOOL serial", "Thermalright WinUSB"],
            usize::from(p.protocol == Protocol::Thermalright),
        );
        combo(
            h,
            107,
            &["Automatic", "0°", "90°", "180°", "270°"],
            p.rotation.map_or(0, |v| 1 + v as usize / 90),
        );
        let mut labels = vec!["Enter IDs manually".to_owned()];
        labels.extend(draft.ids.iter().map(|(v, p)| format!("{v:04X}:{p:04X}")));
        combo(
            h,
            108,
            &labels.iter().map(String::as_str).collect::<Vec<_>>(),
            0,
        );
        return 1;
    }
    if msg != WM_COMMAND {
        return 0;
    }
    let draft = &mut *(GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Draft);
    match w & 65535 {
        108 if w >> 16 == CBN_SELCHANGE as usize => {
            let i = SendDlgItemMessageW(h, 108, CB_GETCURSEL, 0, 0);
            if i > 0
                && let Some((v, p)) = draft.ids.get(i as usize - 1)
            {
                set(h, 102, &format!("{v:04X}"));
                set(h, 103, &format!("{p:04X}"));
            }
        }
        1 => {
            let read = (|| -> Result<Profile> {
                let hex = |id| -> Result<u16> {
                    let s = value(h, id);
                    ensure!(
                        s.len() == 4,
                        "Enter four hexadecimal digits for each USB ID"
                    );
                    Ok(u16::from_str_radix(&s, 16)?)
                };
                let a = SendDlgItemMessageW(h, 107, CB_GETCURSEL, 0, 0);
                let p = Profile {
                    name: value(h, 101).trim().into(),
                    vid: hex(102)?,
                    pid: Some(hex(103)?),
                    width: value(h, 105).parse()?,
                    height: value(h, 106).parse()?,
                    protocol: if SendDlgItemMessageW(h, 104, CB_GETCURSEL, 0, 0) == 0 {
                        Protocol::LovingCool
                    } else {
                        Protocol::Thermalright
                    },
                    rotation: if a > 0 {
                        Some((a - 1) as u16 * 90)
                    } else {
                        None
                    },
                };
                p.validate()?;
                Ok(p)
            })();
            match read {
                Ok(p) => {
                    draft.profile = p;
                    EndDialog(h, 1);
                }
                Err(e) => {
                    MessageBoxW(
                        h,
                        wide(&e.to_string()).as_ptr(),
                        wide("LCD model").as_ptr(),
                        MB_ICONWARNING,
                    );
                }
            }
        }
        2 => {
            EndDialog(h, 0);
        }
        _ => return 0,
    }
    1
}
pub fn edit(h: HWND, profile: Profile) -> Result<Option<Profile>> {
    let ids = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| match p.port_type {
            serialport::SerialPortType::UsbPort(info) => Some((info.vid, info.pid)),
            _ => None,
        })
        .collect();
    let mut draft = Draft { profile, ids };
    let result = unsafe {
        DialogBoxParamW(
            GetModuleHandleW(null()),
            201usize as _,
            h,
            Some(dialog),
            (&mut draft as *mut Draft) as isize,
        )
    };
    ensure!(result >= 0, "Cannot open LCD editor");
    Ok((result == 1).then_some(draft.profile))
}
