use anyhow::{Result, bail};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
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
pub fn tray(
    cc: &eframe::CreationContext<'_>,
    notes: std::sync::mpsc::Sender<&'static str>,
) -> Result<Tray> {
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
            let icon = match build_icon() {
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
                    // Dispatch outside the tray window procedure. A popup pumps its
                    // own messages and must not recursively borrow tray state.
                    while let Ok(event) = TrayIconEvent::receiver().try_recv() {
                        match event {
                            TrayIconEvent::Click {
                                button: MouseButton::Left,
                                button_state: MouseButtonState::Up,
                                ..
                            }
                            | TrayIconEvent::DoubleClick {
                                button: MouseButton::Left,
                                ..
                            } => activate(window, false),
                            TrayIconEvent::Click {
                                button: MouseButton::Right,
                                button_state: MouseButtonState::Up,
                                position,
                                ..
                            } => {
                                let _ = notes.send("tray menu");
                                match popup(
                                    icon.window_handle(),
                                    position.x as i32,
                                    position.y as i32,
                                ) {
                                    OPEN => {
                                        let _ = notes.send("tray open");
                                        activate(window, false)
                                    }
                                    QUIT => {
                                        // Request a normal close first. This thread remains
                                        // independent even if the UI is stuck in a driver.
                                        let _ = notes.send("tray exit");
                                        activate(window, true);
                                        for _ in 0..120 {
                                            use windows_sys::Win32::UI::WindowsAndMessaging::{
                                                PM_REMOVE, PeekMessageW, WM_QUIT,
                                            };
                                            if PeekMessageW(
                                                &mut msg,
                                                std::ptr::null_mut(),
                                                WM_QUIT,
                                                WM_QUIT,
                                                PM_REMOVE,
                                            ) != 0
                                            {
                                                return;
                                            }
                                            std::thread::sleep(std::time::Duration::from_millis(
                                                50,
                                            ));
                                        }
                                        // Only the current process, only on explicit Exit.
                                        use windows_sys::Win32::System::Threading::{
                                            GetCurrentProcess, TerminateProcess,
                                        };
                                        TerminateProcess(GetCurrentProcess(), 1);
                                        return;
                                    }
                                    _ => {}
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        })?;
    Ok(Tray(rx.recv_timeout(std::time::Duration::from_secs(4))??))
}
const OPEN: i32 = 1;
const QUIT: i32 = 2;
fn popup(owner: windows_sys::Win32::Foundation::HWND, x: i32, y: i32) -> i32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    // TPM_RETURNCMD returns the chosen ID directly, without WM_COMMAND
    // routing through the application's window or a menu subclass.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return 0;
        }
        AppendMenuW(
            menu,
            MF_STRING,
            OPEN as usize,
            windows_sys::w!("Open RustyPanel"),
        );
        AppendMenuW(menu, MF_STRING, QUIT as usize, windows_sys::w!("Exit"));
        SetForegroundWindow(owner);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            x,
            y,
            0,
            owner,
            std::ptr::null(),
        );
        DestroyMenu(menu);
        PostMessageW(owner, WM_NULL, 0, 0);
        choice
    }
}
fn build_icon() -> Result<TrayIcon> {
    let im = image::load_from_memory(super::ICON)?.into_rgba8();
    Ok(TrayIconBuilder::new()
        .with_icon(tray_icon::Icon::from_rgba(im.into_raw(), 256, 256)?)
        .with_tooltip("RustyPanel")
        .with_menu_on_left_click(false)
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
