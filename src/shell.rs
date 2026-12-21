use anyhow::Result;
use eframe::egui::{Context, ViewportCommand as Cmd};
use tray_icon::{
    MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};
pub fn tray(ctx: &Context) -> Result<TrayIcon> {
    let menu = Menu::new();
    let open = MenuItem::new("Open RustyPanel", true, None);
    let quit = MenuItem::new("Exit", true, None);
    menu.append(&open)?;
    menu.append(&quit)?;
    let id = quit.id().clone();
    let ctx1 = ctx.clone();
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        if e.id == id {
            EXIT.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        show(&ctx1)
    }));
    let c = ctx.clone();
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if matches!(
            e,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                ..
            }
        ) {
            show(&c)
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
pub static EXIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn show(c: &Context) {
    c.send_viewport_cmd(Cmd::Visible(true));
    c.send_viewport_cmd(Cmd::Minimized(false));
    c.send_viewport_cmd(Cmd::Focus);
    c.request_repaint();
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
