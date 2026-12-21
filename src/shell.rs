use anyhow::{Result, bail};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IsIconic, PostMessageW, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindowAsync, WM_CLOSE,
};

pub static EXIT: AtomicBool = AtomicBool::new(false);

// A hidden viewport may never paint again. Wake the actual root HWND from the
// tray's Win32 event handler before asking egui to process another frame.
fn activate(window: isize, exit: bool) {
    let hwnd = window as *mut std::ffi::c_void;
    if exit {
        EXIT.store(true, Ordering::Release);
    }
    // The tray belongs to the app and is dropped before the root window.
    unsafe {
        ShowWindowAsync(
            hwnd,
            if IsIconic(hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        if exit {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        } else {
            SetForegroundWindow(hwnd);
        }
    }
}
pub struct Tray(u32);
impl Drop for Tray {
    fn drop(&mut self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
        unsafe {
            PostThreadMessageW(self.0, WM_QUIT, 0, 0);
        }
    }
}

// The notification icon owns a separate message queue. It must remain usable
// even while the graphics driver, shell dialog or main event loop is blocked.
pub fn tray(cc: &eframe::CreationContext<'_>) -> Result<Tray> {
    let RawWindowHandle::Win32(handle) = cc.window_handle()?.as_raw() else {
        bail!("Cannot get RustyPanel window")
    };
    let window = handle.hwnd.get();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("notification area".into())
        .spawn(move || {
            use windows_sys::Win32::{
                System::Threading::GetCurrentThreadId,
                UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, TranslateMessage},
            };
            let _icon = match build_icon(window) {
                Ok(icon) => icon,
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            };
            unsafe {
                if tx.send(Ok(GetCurrentThreadId())).is_err() {
                    return;
                }
                let mut msg = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        })?;
    Ok(Tray(rx.recv_timeout(std::time::Duration::from_secs(4))??))
}
fn build_icon(window: isize) -> Result<TrayIcon> {
    let menu = Menu::new();
    let open = MenuItem::new("Open RustyPanel", true, None);
    let quit = MenuItem::new("Exit", true, None);
    menu.append(&open)?;
    menu.append(&quit)?;
    let quit_id = quit.id().clone();
    let open_id = open.id().clone();
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        if e.id == open_id || e.id == quit_id {
            if e.id == quit_id {
                // Explicit Exit only. Normal shutdown allows 1.5s for the
                // writers. If the UI never handles WM_CLOSE, still honor Exit.
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_secs(6));
                    if EXIT.load(Ordering::Acquire) {
                        std::process::exit(0)
                    }
                });
            }
            activate(window, e.id == quit_id);
        }
    }));
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if matches!(
            e,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            }
        ) {
            activate(window, false);
        }
    }));
    let im = image::load_from_memory(super::ICON)?.into_rgba8();
    Ok(TrayIconBuilder::new()
        .with_icon(tray_icon::Icon::from_rgba(im.into_raw(), 256, 256)?)
        .with_tooltip("RustyPanel")
        .with_menu_on_left_click(false)
        .with_menu(Box::new(menu))
        .build()?)
}

#[test]
fn hidden_window_can_be_reopened_and_closed() {
    use std::ptr::null_mut;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    // Use an independent test window with a predefined Windows class.
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            windows_sys::w!("STATIC"),
            windows_sys::w!("RustyPanel test"),
            WS_POPUP,
            0,
            0,
            16,
            16,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        assert!(!hwnd.is_null());
        assert_eq!(IsWindowVisible(hwnd), 0);
        activate(hwnd as isize, false);
        let mut pending = std::mem::zeroed();
        while PeekMessageW(&mut pending, hwnd, 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&pending);
        }
        assert_ne!(IsWindowVisible(hwnd), 0);
        assert!(!EXIT.load(Ordering::Acquire));
        ShowWindow(hwnd, SW_HIDE);
        activate(hwnd as isize, true);
        let mut msg = std::mem::zeroed();
        assert_ne!(
            PeekMessageW(&mut msg, hwnd, WM_CLOSE, WM_CLOSE, PM_REMOVE),
            0
        );
        assert!(EXIT.swap(false, Ordering::AcqRel));
        DispatchMessageW(&msg);
        assert_eq!(IsWindow(hwnd), 0);
    }
}
pub fn startup(enable: bool) -> Result<()> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")?;
    if enable {
        key.set_value(
            "RustyPanel",
            &format!("\"{}\" --tray", std::env::current_exe()?.display()),
        )?
    } else {
        if let Err(e) = key.delete_value("RustyPanel") {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(e.into());
            }
        }
    }
    Ok(())
}
