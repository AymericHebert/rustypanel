#![allow(unsafe_op_in_unsafe_fn)]
use crate::{
    media,
    model::{Display, Profile},
    play,
    portable::*,
    ui::*,
};
use anyhow::{Result, ensure};
use std::{
    cell::RefCell,
    collections::VecDeque,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};
const ICON: u32 = WM_APP + 4;
const OPEN: u32 = WM_APP + 5;
const CLASS: *const u16 = w!("RustyPanelNative");
const OWNER: *const u16 = w!("RustyPanel.Controller");
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn error(s: &str) {
    unsafe {
        MessageBoxW(null_mut(), wide(s).as_ptr(), w!("RustyPanel"), MB_ICONERROR);
    }
}
fn startup(toggle: bool) -> Result<bool> {
    use winreg::{RegKey, enums::*};
    let (k, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")?;
    let enabled = k.get_value::<String, _>("RustyPanel").is_ok();
    if toggle {
        if enabled {
            k.delete_value("RustyPanel")?
        } else {
            k.set_value(
                "RustyPanel",
                &format!("\"{}\" --tray", std::env::current_exe()?.display()),
            )?
        }
    }
    Ok(enabled)
}
unsafe fn popup(hwnd: HWND, items: &[(&str, bool, bool)]) -> usize {
    let m = CreatePopupMenu();
    for (i, (s, checked, disabled)) in items.iter().enumerate() {
        let flags = if s.is_empty() {
            MF_SEPARATOR
        } else if *checked {
            MF_CHECKED
        } else if *disabled {
            MF_GRAYED
        } else {
            MF_STRING
        };
        AppendMenuW(m, flags, i + 1, wide(s).as_ptr());
    }
    let mut p = POINT::default();
    GetCursorPos(&mut p);
    SetForegroundWindow(hwnd);
    let id = TrackPopupMenu(
        m,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
        p.x,
        p.y,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(m);
    PostMessageW(hwnd, WM_NULL, 0, 0);
    id as usize
}
enum Event {
    Show,
    Menu,
    Close,
    Paint,
    Tick,
    Preview,
    Down(i32, i32),
    Motion(i32, i32),
    Lost,
    Escape,
    Wheel(i32),
    Click(i32, i32, bool),
    Drop(Vec<PathBuf>, i32),
    RestoreIcon,
    Exit,
}
thread_local! {
 static EVENTS:RefCell<VecDeque<Event>>=RefCell::default();
 static RESTART:std::cell::Cell<u32>=const{std::cell::Cell::new(0)};
}
fn enqueue(e: Event) {
    EVENTS.with(|q| q.borrow_mut().push_back(e))
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            EndPaint(hwnd, &ps);
            enqueue(Event::Paint)
        }
        WM_GETMINMAXINFO => {
            (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 820, y: 500 };
        }
        WM_CLOSE => enqueue(Event::Close),
        WM_ENDSESSION if wp != 0 => enqueue(Event::Exit),
        WM_TIMER if wp == 2 => enqueue(Event::Preview),
        WM_TIMER => enqueue(Event::Tick),
        WM_LBUTTONDOWN => enqueue(Event::Down(lp as i16 as i32, (lp >> 16) as i16 as i32)),
        WM_MOUSEMOVE if wp & 1 != 0 => {
            enqueue(Event::Motion(lp as i16 as i32, (lp >> 16) as i16 as i32))
        }
        WM_CAPTURECHANGED => enqueue(Event::Lost),
        WM_KEYDOWN if wp == 27 => enqueue(Event::Escape),
        WM_MOUSEWHEEL => enqueue(Event::Wheel((wp >> 16) as i16 as i32)),
        WM_LBUTTONUP | WM_RBUTTONUP => enqueue(Event::Click(
            lp as i16 as i32,
            (lp >> 16) as i16 as i32,
            msg == WM_RBUTTONUP,
        )),
        WM_DROPFILES => {
            let drop = wp as HDROP;
            let mut pt = POINT::default();
            DragQueryPoint(drop, &mut pt);
            let mut files = vec![];
            for i in 0..DragQueryFileW(drop, u32::MAX, null_mut(), 0) {
                let n = DragQueryFileW(drop, i, null_mut(), 0);
                let mut buf = vec![0; n as usize + 1];
                DragQueryFileW(drop, i, buf.as_mut_ptr(), n + 1);
                files.push(std::ffi::OsString::from_wide(&buf[..n as usize]).into());
            }
            DragFinish(drop);
            enqueue(Event::Drop(files, pt.y))
        }
        OPEN => enqueue(Event::Show),
        ICON => match lp as u32 {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => enqueue(Event::Show),
            WM_RBUTTONUP | WM_CONTEXTMENU => enqueue(Event::Menu),
            _ => (),
        },
        _ if msg != 0 && msg == RESTART.with(|v| v.get()) => enqueue(Event::RestoreIcon),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}
unsafe fn register() -> Result<HICON> {
    let module = GetModuleHandleW(null());
    let icon = LoadIconW(module, 1usize as _);
    let wc = WNDCLASSW {
        hInstance: module,
        lpfnWndProc: Some(proc),
        hIcon: icon,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: CLASS,
        style: CS_HREDRAW | CS_VREDRAW,
        ..Default::default()
    };
    ensure!(
        RegisterClassW(&wc) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS,
        "Cannot register window"
    );
    Ok(icon)
}
unsafe fn window(hidden: bool) -> Result<HWND> {
    let mut area = RECT::default();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0);
    let w = (area.right - area.left - 32).clamp(820, 1050);
    let h = (area.bottom - area.top - 32).clamp(500, 1030);
    let hwnd = CreateWindowExW(
        0,
        CLASS,
        if hidden {
            OWNER
        } else {
            w!("RustyPanel 0.4.0")
        },
        if hidden {
            WS_POPUP
        } else {
            WS_OVERLAPPEDWINDOW
        },
        area.left + (area.right - area.left - w) / 2,
        area.top + (area.bottom - area.top - h) / 2,
        w,
        h,
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    ensure!(!hwnd.is_null(), "Cannot create window");
    if !hidden {
        DragAcceptFiles(hwnd, 1);
        #[link(name = "dwmapi")]
        unsafe extern "system" {
            fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, v: &i32, len: u32) -> i32;
        }
        DwmSetWindowAttribute(hwnd, 20, &1, 4);
    }
    Ok(hwnd)
}
enum Update {
    Import(Result<Vec<PathBuf>>, Option<(u16, Option<u16>)>),
    Vendors(usize),
}
type Thumbs = Receiver<(PathBuf, image::RgbaImage)>;
struct App {
    owner: HWND,
    main: HWND,
    icon: HICON,
    view: View,
    editor: Option<Editor>,
    saving: Option<Receiver<Result<PathBuf>>>,
    config: Config,
    workers: Vec<play::Worker>,
    status: Vec<String>,
    thumbs: Option<Thumbs>,
    tx: Sender<Update>,
    rx: Receiver<Update>,
    exit: bool,
}
impl App {
    unsafe fn tray(&self, op: u32) -> bool {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as _,
            hWnd: self.owner,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            hIcon: self.icon,
            uCallbackMessage: ICON,
            ..Default::default()
        };
        let tip = wide("RustyPanel");
        data.szTip[..tip.len()].copy_from_slice(&tip);
        Shell_NotifyIconW(op, &data) != 0
    }
    fn refresh(&mut self) {
        if self.main.is_null() {
            return;
        }
        let mut paths = library(&self.config.library());
        self.view.files = paths.clone();
        for panel in &self.config.panels {
            if let Some(file) = &panel.file
                && !paths.contains(file)
            {
                paths.push(file.clone())
            }
        }
        self.view.thumbs.retain(|k, _| paths.contains(k));
        paths.retain(|p| !self.view.thumbs.contains_key(p));
        let (tx, rx) = mpsc::sync_channel(6);
        self.thumbs = Some(rx);
        thread::spawn(move || {
            for p in paths {
                if let Ok(img) = media::preview(&p) {
                    let mut pic = img.thumbnail(448, 248).into_rgba8();
                    for px in pic.chunks_exact_mut(4) {
                        px.swap(0, 2)
                    }
                    if tx.send((p, pic)).is_err() {
                        break;
                    }
                }
            }
        });
    }
    fn import(&self, target: Option<usize>, files: Option<Vec<PathBuf>>) {
        let target = target.map(|i| {
            let p = &self.config.panels[i].profile;
            (p.vid, p.pid)
        });
        let dir = self.config.library();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let files = files.or_else(|| {
                let dlg = rfd::FileDialog::new().add_filter(
                    "Wallpapers",
                    &[
                        "gif", "png", "jpg", "jpeg", "bmp", "tif", "tiff", "webp", "ico", "avif",
                        "heic", "zt", "mp4", "mov", "avi", "webm", "wmv", "mkv",
                    ],
                );
                if target.is_some() {
                    dlg.pick_file().map(|f| vec![f])
                } else {
                    dlg.pick_files()
                }
            });
            if let Some(paths) = files {
                let result = paths.iter().map(|p| import(&dir, p, None)).collect();
                let _ = tx.send(Update::Import(result, target));
            }
        });
    }
    fn apply(&mut self, i: usize) -> Result<()> {
        let p = self.config.panels[i].clone();
        self.workers[i]
            .tx
            .send(Some(p))
            .map_err(|_| anyhow::anyhow!("Display worker stopped"))?;
        self.config.save()
    }
    fn assign(&mut self, i: usize, path: Option<PathBuf>) -> Result<()> {
        if let Some(p) = &path {
            self.config.recent.retain(|v| v != p);
            self.config.recent.insert(0, p.clone());
            self.config.recent.truncate(16);
        }
        self.config.panels[i].pattern = false;
        self.config.panels[i].file = path;
        self.apply(i)
    }
    unsafe fn remove(&mut self, path: &Path) -> Result<()> {
        let question = format!(
            "Move {} to the Recycle Bin?\nAny screen using it will return to its placeholder.",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        if MessageBoxW(
            self.main,
            wide(&question).as_ptr(),
            w!("RustyPanel"),
            MB_OKCANCEL | MB_ICONQUESTION,
        ) != IDOK
        {
            return Ok(());
        }
        let mut from = wide(&path.to_string_lossy());
        from.push(0);
        let mut op = SHFILEOPSTRUCTW {
            hwnd: self.main,
            wFunc: FO_DELETE,
            pFrom: from.as_ptr(),
            fFlags: (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING) as _,
            ..Default::default()
        };
        ensure!(SHFileOperationW(&mut op) == 0, "Cannot remove wallpaper");
        if op.fAnyOperationsAborted == 0 && !path.exists() {
            self.config.recent.retain(|p| p != path);
            for i in 0..self.config.panels.len() {
                if self.config.panels[i].file.as_deref() == Some(path) {
                    self.assign(i, None)?
                }
            }
            self.refresh()
        }
        Ok(())
    }
    fn change_model(&mut self, index: Option<usize>, profile: Option<Profile>) -> Result<()> {
        let mut config = self.config.clone();
        if let Some(i) = index {
            ensure!(i >= 2 && i < config.panels.len(), "Built-in model");
        }
        if let Some(p) = profile {
            p.validate()?;
            ensure!(
                !config
                    .panels
                    .iter()
                    .enumerate()
                    .any(|(i, d)| Some(i) != index
                        && d.profile.vid == p.vid
                        && d.profile.pid == p.pid),
                "This USB ID already has a profile"
            );
            if let Some(i) = index {
                config.panels[i].profile = p;
                config.panels[i].pattern = false;
            } else {
                let mut d = Display::from(p);
                d.argus_path = config.panels[0].argus_path.clone();
                config.panels.push(d);
            }
        } else if let Some(i) = index {
            config.panels.remove(i);
        } else {
            return Ok(());
        }
        Config::exclusions(&mut config.panels);
        config.save()?;
        let old = std::mem::replace(&mut self.config, config);
        let removed = self.config.panels.len() < old.panels.len();
        if removed {
            let i = index.unwrap();
            let worker = self.workers.remove(i);
            let _ = worker.tx.send(None);
            self.status.remove(i);
            self.view.target = self.view.target.and_then(|target| {
                if target == i {
                    None
                } else {
                    Some(target - usize::from(target > i))
                }
            });
        }
        for (i, d) in self.config.panels.iter().enumerate() {
            if i == self.workers.len() {
                self.workers.push(play::start(d.clone()));
                self.status.push("Connecting…".into());
            } else {
                let previous = if removed && i >= index.unwrap() {
                    i + 1
                } else {
                    i
                };
                if old.panels[previous] != *d {
                    let _ = self.workers[i].tx.send(Some(d.clone()));
                }
            }
        }
        Ok(())
    }
    unsafe fn leave_editor(&mut self) {
        self.editor = None;
        self.saving = None;
        KillTimer(self.owner, 2);
    }
    unsafe fn commit_editor(&mut self, path: PathBuf) -> Result<()> {
        let e = self.editor.as_ref().unwrap();
        let i = e.panel;
        let mut next = self.config.clone();
        let mut display = e.draft.clone();
        let crop = display.crop();
        display.set_crop(None);
        display.file = Some(path.clone());
        display.set_crop(crop);
        next.panels[i] = display;
        next.recent.retain(|p| p != &path);
        next.recent.insert(0, path);
        next.recent.truncate(16);
        next.save()?;
        self.config = next;
        self.leave_editor();
        self.refresh();
        self.workers[i]
            .tx
            .send(Some(self.config.panels[i].clone()))
            .map_err(|_| anyhow::anyhow!("Display worker stopped"))?;
        Ok(())
    }
    unsafe fn edit_action(&mut self, a: EditAction) -> Result<()> {
        let editor = self.editor.as_mut().unwrap();
        match a {
            EditAction::None => (),
            EditAction::Cancel => self.leave_editor(),
            EditAction::Change => {
                if let Some(path) = pick_wallpaper() {
                    editor.change(path, &self.config.panels[editor.panel]);
                }
            }
            EditAction::Apply => {
                let path = editor.draft.file.clone().unwrap();
                if editor.external {
                    let dir = self.config.library();
                    let (tx, rx) = mpsc::channel();
                    self.saving = Some(rx);
                    editor.saving = true;
                    thread::spawn(move || {
                        let _ = tx.send(import(&dir, &path, None));
                    });
                } else {
                    self.commit_editor(path)?
                }
            }
        }
        Ok(())
    }
    unsafe fn action(&mut self, action: Action) -> Result<()> {
        let h = self.main;
        let item = |s| (s, false, false);
        match action {
            Action::Edit(i) => {
                let mut draft = self.config.panels[i].clone();
                let external = draft.file.as_ref().is_none_or(|p| !p.is_file());
                if external {
                    let Some(path) = pick_wallpaper() else {
                        return Ok(());
                    };
                    draft.file = Some(path);
                }
                let target = screen_size(&self.status[i]).unwrap_or_else(|| draft.offline_size());
                self.editor = Some(Editor::new(i, draft, target, external));
                SetTimer(self.owner, 2, 25, None);
            }
            Action::Page(page) => {
                self.view.page = page;
                self.view.scroll = 0;
                if page == 3 {
                    self.view.startup = startup(false)?;
                }
            }
            Action::Target => {
                let mut options = vec![("Choose on click", self.view.target.is_none(), false)];
                options.extend(
                    self.config.panels.iter().enumerate().map(|(i, d)| {
                        (d.profile.name.as_str(), self.view.target == Some(i), false)
                    }),
                );
                let id = popup(h, &options);
                if id > 0 {
                    self.view.target = id.checked_sub(2);
                }
            }
            Action::Pause => {
                play::PAUSED.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
            }
            Action::Theme => {
                let names = ["System", "Light", "Dark"];
                let current = self
                    .config
                    .values
                    .get("theme")
                    .map(String::as_str)
                    .unwrap_or("Dark");
                let menu: Vec<_> = names.iter().map(|n| (*n, *n == current, false)).collect();
                let id = popup(h, &menu);
                if id > 0 {
                    self.config
                        .values
                        .insert("theme".into(), names[id - 1].into());
                    self.config.save()?;
                }
            }
            Action::Tray => {
                let v = self
                    .config
                    .values
                    .entry("close_to_tray".into())
                    .or_insert("1".into());
                *v = if v == "0" { "1" } else { "0" }.into();
                self.config.save()?;
            }
            Action::Startup => {
                startup(true)?;
                self.view.startup = startup(false)?;
            }
            Action::Layout(i) => {
                let d = &mut self.config.panels[i];
                let sizes = [25, 35, 50, 65, 75, 85, 100];
                let labels: Vec<_> = sizes.iter().map(|n| format!("{n}%")).collect();
                let mut items = vec![
                    ("Fill", d.crop().is_none() && !d.contain, false),
                    ("Contain", d.crop().is_none() && d.contain, false),
                    item(""),
                ];
                items.extend(
                    labels
                        .iter()
                        .zip(sizes)
                        .map(|(s, v)| (s.as_str(), v == d.scale, false)),
                );
                match popup(h, &items) {
                    1 => d.contain = false,
                    2 => d.contain = true,
                    n if n >= 4 => d.scale = sizes[n - 4],
                    _ => return Ok(()),
                };
                d.set_crop(None);
                self.apply(i)?;
            }
            Action::NewModel => {
                let mut draft = Profile::builtins().remove(0);
                draft.name = "New LCD".into();
                draft.width = 480;
                draft.height = 480;
                if let Some(p) = crate::profile_editor::edit(h, draft)? {
                    self.change_model(None, Some(p))?;
                    self.view.page = 2;
                }
            }
            Action::ImportModel => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("LCD profile", &["json"])
                    .pick_file()
                {
                    let p = serde_json::from_slice(&std::fs::read(path)?)?;
                    if let Some(p) = crate::profile_editor::edit(h, p)? {
                        self.change_model(None, Some(p))?;
                    }
                }
            }
            Action::Model(i) => {
                let d = &self.config.panels[i];
                let menu = [
                    ("Edit model", false, i < 2),
                    item("Duplicate"),
                    item("Export JSON"),
                    ("Remove model", false, i < 2),
                    item(""),
                    (
                        if d.pattern {
                            "Stop test pattern"
                        } else {
                            "Show test pattern"
                        },
                        false,
                        !d.enabled,
                    ),
                ];
                match popup(h, &menu) {
                    n @ 1..=2 => {
                        let mut p = d.profile.clone();
                        if n == 2 {
                            p.name.push_str(" copy");
                            p.pid = None;
                        }
                        if let Some(p) = crate::profile_editor::edit(h, p)? {
                            self.change_model((n == 1).then_some(i), Some(p))?;
                        }
                    }
                    3 => {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("JSON", &["json"])
                            .set_file_name("profile.json")
                            .save_file()
                        {
                            std::fs::write(path, serde_json::to_vec_pretty(&d.profile)?)?;
                        }
                    }
                    4 => {
                        if MessageBoxW(
                            h,
                            wide(&format!("Remove {} from RustyPanel?", d.profile.name)).as_ptr(),
                            w!("Remove LCD model"),
                            MB_OKCANCEL,
                        ) == IDOK
                        {
                            self.change_model(Some(i), None)?;
                        }
                    }
                    6 => {
                        self.config.panels[i].pattern = !self.config.panels[i].pattern;
                        self.workers[i]
                            .tx
                            .send(Some(self.config.panels[i].clone()))?;
                    }
                    _ => (),
                }
            }
            Action::Pick(i) => self.import(Some(i), None),
            Action::Add => self.import(None, None),
            Action::Reconnect(i) => {
                self.config.panels[i].reconnect += 1;
                self.workers[i]
                    .tx
                    .send(Some(self.config.panels[i].clone()))?;
            }
            Action::Power(i) => {
                let p = &mut self.config.panels[i];
                p.enabled = !p.enabled;
                self.apply(i)?
            }
            Action::Rotate(i) => {
                let p = &mut self.config.panels[i];
                let angles = [None, Some(0), Some(90), Some(180), Some(270)];
                let opts = ["Automatic", "0°", "90°", "180°", "270°"];
                let menu: Vec<_> = opts
                    .iter()
                    .zip(angles)
                    .map(|(s, a)| (*s, p.profile.rotation == a, false))
                    .collect();
                let choice = popup(h, &menu);
                if choice > 0 {
                    p.profile.rotation = angles[choice - 1];
                    self.apply(i)?
                }
            }
            Action::Stats(i) => {
                let p = &mut self.config.panels[i];
                match popup(
                    h,
                    &[
                        ("Show CPU / GPU stats", p.stats, false),
                        item(""),
                        ("Top", p.top, false),
                        ("Bottom", !p.top, false),
                        item(""),
                        ("Small", p.size == 60, false),
                        ("Medium", p.size == 80, false),
                        ("Large", p.size == 100, false),
                        ("Extra large", p.size == 130, false),
                    ],
                ) {
                    1 => p.stats = !p.stats,
                    3 => p.top = true,
                    4 => p.top = false,
                    n @ 6..=9 => p.size = [60, 80, 100, 130][n - 6],
                    _ => return Ok(()),
                }
                self.apply(i)?
            }
            Action::Folder => {
                std::process::Command::new("explorer.exe")
                    .arg(self.config.library())
                    .spawn()?;
            }
            Action::Vendor => {
                let dir = self.config.library();
                let tx = self.tx.clone();
                thread::spawn(move || {
                    let n = library(&dir).len();
                    vendors(&dir);
                    let _ = tx.send(Update::Vendors(library(&dir).len().saturating_sub(n)));
                });
            }
            Action::Tile(p) => {
                let names: Vec<_> = self
                    .config
                    .panels
                    .iter()
                    .map(|d| format!("Show on {}", d.profile.name))
                    .collect();
                let n = names.len();
                let mut menu: Vec<_> = names.iter().map(|s| (s.as_str(), false, false)).collect();
                menu.extend([
                    item("Show on all screens"),
                    item(""),
                    item("Show in folder"),
                    item("Remove from library"),
                ]);
                match popup(h, &menu) {
                    id if (1..=n).contains(&id) => self.assign(id - 1, Some(p))?,
                    id if id == n + 1 => {
                        for i in 0..n {
                            self.assign(i, Some(p.clone()))?;
                        }
                    }
                    id if id == n + 3 => {
                        std::process::Command::new("explorer.exe")
                            .arg("/select,")
                            .arg(p)
                            .spawn()?;
                    }
                    id if id == n + 4 => self.remove(&p)?,
                    _ => (),
                }
            }
        }
        Ok(())
    }
    unsafe fn handle(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Show => {
                if self.main.is_null() {
                    self.main = window(false)?;
                    self.refresh();
                }
                ShowWindow(
                    self.main,
                    if IsIconic(self.main) != 0 {
                        SW_RESTORE
                    } else {
                        SW_SHOW
                    },
                );
                SetForegroundWindow(self.main);
            }
            Event::Menu => {
                let names: Vec<_> = self
                    .config
                    .panels
                    .iter()
                    .zip(&self.status)
                    .map(|(d, s)| format!("{}   {s}", d.profile.name))
                    .collect();
                let n = names.len();
                let mut menu = vec![("Open RustyPanel", false, false), ("", false, false)];
                menu.extend(names.iter().map(|s| (s.as_str(), false, true)));
                menu.extend([
                    ("", false, false),
                    ("Start with Windows", startup(false).unwrap_or(false), false),
                    ("Exit", false, false),
                ]);
                match popup(self.owner, &menu) {
                    1 => enqueue(Event::Show),
                    v if v == n + 4 => {
                        startup(true)?;
                        self.view.startup = startup(false)?;
                    }
                    v if v == n + 5 => self.exit = true,
                    _ => (),
                }
            }
            Event::Close => {
                if self.editor.is_some() {
                    self.leave_editor();
                }
                if self
                    .config
                    .values
                    .get("close_to_tray")
                    .is_some_and(|s| s == "0")
                {
                    self.exit = true;
                }
                if !self.main.is_null() {
                    DestroyWindow(self.main);
                    self.main = null_mut();
                    self.view = View::default();
                    self.thumbs = None;
                }
            }
            Event::Exit => self.exit = true,
            Event::RestoreIcon => {
                self.tray(NIM_ADD);
            }
            Event::Preview => {
                if let Some(editor) = &mut self.editor {
                    if let Some(rx) = &self.saving
                        && let Ok(result) = rx.try_recv()
                    {
                        editor.saving = false;
                        self.saving = None;
                        self.commit_editor(result?)?;
                    } else if !editor.poll() {
                        return Ok(());
                    }
                } else {
                    return Ok(());
                }
            }
            Event::Escape => {
                if self.editor.is_some() {
                    self.leave_editor();
                } else {
                    return Ok(());
                }
            }
            Event::Down(x, y) => {
                if let Some(e) = &mut self.editor
                    && e.down(x, y)
                {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetCapture(self.main);
                } else {
                    return Ok(());
                }
            }
            Event::Motion(x, y) => {
                if !self.editor.as_mut().is_some_and(|e| e.moved(x, y)) {
                    return Ok(());
                }
            }
            Event::Lost => {
                if !self.editor.as_mut().is_some_and(|e| e.release()) {
                    return Ok(());
                }
            }
            Event::Click(x, y, context) if self.editor.is_some() => {
                if context {
                    return Ok(());
                }
                let a = self.editor.as_mut().unwrap().click(self.main, x, y);
                windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                self.edit_action(a)?;
            }
            Event::Click(x, y, context) => {
                if let Some(a) = self.view.hit(x, y) {
                    if !context
                        && self.view.page == 1
                        && let (Action::Tile(path), Some(i)) = (&a, self.view.target)
                    {
                        self.assign(i, Some(path.clone()))?;
                    } else {
                        self.action(a)?
                    }
                }
            }
            Event::Wheel(n) if self.editor.is_some() => {
                self.editor.as_mut().unwrap().zoom(n.signum() * 5)
            }
            Event::Drop(files, _) if self.editor.is_some() => {
                let e = self.editor.as_mut().unwrap();
                if !e.saving
                    && let Some(path) = files.into_iter().find(|p| supported(p))
                {
                    e.change(path, &self.config.panels[e.panel])
                }
            }
            Event::Wheel(n) => self.view.scroll = (self.view.scroll - n).clamp(0, self.view.max),
            Event::Drop(files, y) => {
                let target = self.view.hits.iter().find_map(|(r, a)| {
                    if let Action::Pick(i) = a
                        && y >= r.top - 125
                        && y < r.bottom + 20
                    {
                        Some(*i)
                    } else {
                        None
                    }
                });
                self.import(target, Some(files));
            }
            Event::Tick => {
                let mut dirty = false;
                for (worker, status) in self.workers.iter().zip(&mut self.status) {
                    for value in worker.states.try_iter() {
                        dirty |= value != *status;
                        *status = value;
                    }
                }
                if let Some(editor) = &mut self.editor
                    && let Some(size) = screen_size(&self.status[editor.panel])
                {
                    dirty |= editor.retarget(size);
                }
                if let Some(rx) = &self.thumbs {
                    for (path, img) in rx.try_iter().take(12) {
                        self.view.thumbs.insert(path, img);
                        dirty = true;
                    }
                }
                while let Ok(update) = self.rx.try_recv() {
                    self.refresh();
                    dirty = true;
                    match update {
                        Update::Import(r, target) => {
                            let target = target.and_then(|id| {
                                self.config
                                    .panels
                                    .iter()
                                    .position(|d| (d.profile.vid, d.profile.pid) == id)
                            });
                            if let (Some(i), Some(path)) = (target, r?.into_iter().next()) {
                                if !self.editor.as_ref().is_some_and(|e| e.panel == i) {
                                    self.assign(i, Some(path))?
                                }
                            }
                        }
                        Update::Vendors(n) => {
                            MessageBoxW(
                                self.main,
                                wide(&format!("{n} new wallpapers imported.")).as_ptr(),
                                w!("RustyPanel"),
                                MB_ICONINFORMATION,
                            );
                        }
                    }
                }
                if !dirty {
                    return Ok(());
                }
            }
            Event::Paint => (),
        }
        if !self.main.is_null() && IsIconic(self.main) == 0 {
            let dc = GetDC(self.main);
            if !dc.is_null() {
                if let Some(e) = &mut self.editor {
                    e.paint(self.main, dc, self.icon)
                } else {
                    self.view
                        .paint(self.main, dc, &self.config, &self.status, self.icon);
                }
                ReleaseDC(self.main, dc);
            }
        }
        Ok(())
    }
}
fn pick_wallpaper() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter(
            "Wallpapers",
            &[
                "gif", "png", "jpg", "jpeg", "bmp", "tif", "tiff", "webp", "ico", "avif", "heic",
                "zt", "mp4", "mov", "avi", "webm", "wmv", "mkv",
            ],
        )
        .pick_file()
}
pub fn run() -> Result<()> {
    unsafe {
        let lock = CreateMutexW(null(), 0, w!("Local\\RustyPanel.Native"));
        ensure!(!lock.is_null(), "Cannot start RustyPanel");
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let h = FindWindowW(CLASS, OWNER);
            if !h.is_null() {
                PostMessageW(h, OPEN, 0, 0);
            }
            return Ok(());
        }
        let config = Config::read(std::env::current_exe()?.parent().unwrap().to_owned())?;
        let icon = register()?;
        RESTART.with(|v| v.set(RegisterWindowMessageW(w!("TaskbarCreated"))));
        let owner = window(true)?;
        let (tx, rx) = mpsc::channel();
        let mut app = App {
            owner,
            main: null_mut(),
            icon,
            view: View::default(),
            editor: None,
            saving: None,
            workers: config.panels.iter().cloned().map(play::start).collect(),
            status: vec!["Connecting…".into(); config.panels.len()],
            config,
            thumbs: None,
            tx,
            rx,
            exit: false,
        };
        ensure!(app.tray(NIM_ADD), "Could not add the RustyPanel tray icon");
        SetTimer(owner, 1, 250, None);
        if !std::env::args().any(|s| s == "--tray" || s == "-tray") {
            PostMessageW(owner, OPEN, 0, 0);
        }
        let mut msg = MSG::default();
        while !app.exit && GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            while let Some(e) = EVENTS.with(|q| q.borrow_mut().pop_front()) {
                if let Err(e) = app.handle(e) {
                    error(&format!("{e:#}"))
                }
                if app.exit {
                    break;
                }
            }
        }
        app.leave_editor();
        app.tray(NIM_DELETE);
        KillTimer(owner, 1);
        DestroyWindow(owner);
        for w in &app.workers {
            let _ = w.tx.send(None);
        }
        let until = Instant::now() + Duration::from_millis(1200);
        while app.workers.iter().any(|w| !w.thread.is_finished()) && Instant::now() < until {
            thread::sleep(Duration::from_millis(10));
        }
        CloseHandle(lock);
    }
    Ok(())
}

#[test]
fn close_and_reopen() {
    unsafe {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::read(dir.path().into()).unwrap();
        let icon = register().unwrap();
        let owner = window(true).unwrap();
        let (tx, rx) = mpsc::channel();
        let mut app = App {
            owner,
            main: null_mut(),
            icon,
            view: View::default(),
            editor: None,
            saving: None,
            workers: vec![],
            config,
            status: vec!["480 × 480    270°".into(), "Disconnected".into()],
            thumbs: None,
            tx,
            rx,
            exit: false,
        };
        for _ in 0..3 {
            eprintln!("Show window");
            app.handle(Event::Show).unwrap();
            let h = app.main;
            assert!(IsWindow(h) != 0 && app.view.hits.len() >= 10);
            eprintln!("Close window");
            app.handle(Event::Close).unwrap();
            assert!(IsWindow(h) == 0 && IsWindow(owner) != 0);
        }
        DestroyWindow(owner);
    }
}

#[test]
fn draft_cancel_and_apply_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config::read(dir.path().into()).unwrap();
    let path = config.library().join("sample.png");
    image::RgbImage::new(200, 50).save(&path).unwrap();
    config.panels[0].file = Some(path);
    config.save().unwrap();
    let ini = dir.path().join("RustyPanel.ini");
    let before = std::fs::read(&ini).unwrap();
    let (tx, rx) = mpsc::channel();
    let (send, updates) = mpsc::channel();
    let worker = play::Worker {
        tx: send,
        states: mpsc::channel().1,
        thread: thread::spawn(|| {}),
    };
    unsafe {
        let icon = register().unwrap();
        let owner = window(true).unwrap();
        let mut app = App {
            owner,
            main: null_mut(),
            icon,
            view: View::default(),
            editor: None,
            saving: None,
            config,
            workers: vec![worker],
            status: vec!["480 × 480    270°".into()],
            thumbs: None,
            tx,
            rx,
            exit: false,
        };
        for apply in [false, true] {
            app.action(Action::Edit(0)).unwrap();
            let d = &mut app.editor.as_mut().unwrap().draft;
            d.set_crop(Some(crate::model::Crop {
                x: 150000,
                y: 500000,
                zoom: 125,
            }));
            d.stats = true;
            d.style.gpu.bar = false;
            assert!(updates.try_recv().is_err());
            assert_eq!(std::fs::read(&ini).unwrap(), before);
            if !apply {
                app.edit_action(EditAction::Cancel).unwrap();
                assert!(app.config.panels[0].crop().is_none());
                assert_eq!(std::fs::read(&ini).unwrap(), before);
            } else {
                app.edit_action(EditAction::Apply).unwrap();
                let applied = updates.try_recv().unwrap().unwrap();
                assert_eq!(applied.crop().unwrap().zoom, 125);
                assert!(applied.stats && !applied.style.gpu.bar);
                assert_eq!(applied, Config::read(dir.path().into()).unwrap().panels[0]);
            }
            assert!(app.editor.is_none() && updates.try_recv().is_err());
        }
        DestroyWindow(owner);
    }
}
