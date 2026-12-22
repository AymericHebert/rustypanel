#![allow(unsafe_op_in_unsafe_fn)]
use crate::portable::Config;
use std::{collections::HashMap, path::PathBuf, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{ProcessStatus::*, Threading::*},
    UI::WindowsAndMessaging::*,
};

#[derive(Clone)]
pub enum Action {
    Pick(usize),
    Edit(usize),
    Rotate(usize),
    Stats(usize),
    Page(usize),
    Target,
    Layout(usize),
    NewModel,
    ImportModel,
    Model(usize),
    Theme,
    Tray,
    Startup,
    Pause,
    Power(usize),
    Reconnect(usize),
    Add,
    Folder,
    Vendor,
    Tile(PathBuf),
}
#[derive(Default)]
pub struct View {
    pub hits: Vec<(RECT, Action)>,
    pub files: Vec<PathBuf>,
    pub thumbs: HashMap<PathBuf, image::RgbaImage>,
    pub scroll: i32,
    pub max: i32,
    pub page: usize,
    pub startup: bool,
    pub target: Option<usize>,
}
fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
fn color(n: u32) -> u32 {
    n.swap_bytes() >> 8
}
const WHITE: u32 = 0xf3f6ff;
const DIM: u32 = 0xa0afc9;
const BLUE: u32 = 0x5385fa;
const CARD: u32 = 0x181b23;
const BG: u32 = 0x0e1016;
const BUTTON: u32 = 0x282e3b;
struct Canvas(HDC, bool);
impl Canvas {
    fn color(&self, n: u32) -> u32 {
        color(if self.1 {
            match n {
                WHITE => 0x202634,
                DIM => 0x495771,
                CARD => 0xffffff,
                BG => 0xf3f5fa,
                BUTTON => 0xdde4ef,
                BLUE => 0xa3c2ff,
                _ => n,
            }
        } else {
            n
        })
    }
}
pub fn light(conf: &Config) -> bool {
    match conf.values.get("theme").map(String::as_str) {
        Some("Light") => true,
        Some("System") => {
            winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
                .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
                .and_then(|key| key.get_value::<u32, _>("AppsUseLightTheme"))
                .unwrap_or(1)
                != 0
        }
        _ => false,
    }
}

impl Canvas {
    unsafe fn fill(&self, r: RECT, c: u32, radius: i32) {
        let brush = CreateSolidBrush(self.color(c));
        let old = SelectObject(self.0, brush);
        let pen = SelectObject(self.0, GetStockObject(NULL_PEN));
        RoundRect(
            self.0,
            r.left,
            r.top,
            r.right + 1,
            r.bottom + 1,
            radius,
            radius,
        );
        SelectObject(self.0, pen);
        SelectObject(self.0, old);
        DeleteObject(brush);
    }
    unsafe fn text(&self, mut r: RECT, s: &str, px: i32, c: u32, center: bool) {
        if s.is_empty() {
            return;
        }
        let font = CreateFontW(
            -px,
            0,
            0,
            0,
            if px >= 18 || center { 600 } else { 400 },
            0,
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            windows_sys::core::w!("Segoe UI"),
        );
        let old = SelectObject(self.0, font);
        SetTextColor(self.0, self.color(c));
        SetBkMode(self.0, TRANSPARENT as _);
        let mut str: Vec<u16> = s.encode_utf16().chain([0]).collect();
        DrawTextW(
            self.0,
            str.as_mut_ptr(),
            -1,
            &mut r,
            DT_SINGLELINE
                | DT_VCENTER
                | DT_NOPREFIX
                | DT_END_ELLIPSIS
                | if center { DT_CENTER } else { 0 },
        );
        SelectObject(self.0, old);
        DeleteObject(font);
    }
    unsafe fn photo(
        &self,
        r: RECT,
        pic: Option<&image::RgbaImage>,
        aspect: Option<(u32, u32)>,
        layout: Option<(bool, u32)>,
    ) {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let Some(pic) = pic else {
            self.fill(r, BG, 16);
            self.text(r, "Drop a file here", 14, DIM, true);
            return;
        };
        let (sw, sh) = (pic.width() as i32, pic.height() as i32);
        let (mut dw, mut dh) = (w, h);
        if let Some((a, b)) = aspect {
            dw = dw.min(h * a as i32 / b as i32);
            dh = dh.min(w * b as i32 / a as i32);
        }
        if let Some((contain, scale)) = layout {
            self.fill(
                rect(r.left + (w - dw) / 2, r.top + (h - dh) / 2, dw, dh),
                0x000000,
                0,
            );
            dw = (dw * scale as i32 / 100).max(1);
            dh = (dh * scale as i32 / 100).max(1);
            if contain {
                let aw = dw;
                dw = dw.min(dh * sw / sh).max(1);
                dh = dh.min(aw * sh / sw).max(1);
            }
        }
        let (cw, ch) = ((sh * dw / dh.max(1)).min(sw), (sw * dh / dw.max(1)).min(sh));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as _,
                biWidth: sw,
                biHeight: -sh,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        SetStretchBltMode(self.0, HALFTONE);
        SetBrushOrgEx(self.0, 0, 0, null_mut());
        StretchDIBits(
            self.0,
            r.left + (w - dw) / 2,
            r.top + (h - dh) / 2,
            dw,
            dh,
            (sw - cw) / 2,
            (sh - ch) / 2,
            cw,
            ch,
            pic.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}
impl View {
    pub fn hit(&self, x: i32, y: i32) -> Option<Action> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
            .map(|v| v.1.clone())
    }
    pub unsafe fn paint(
        &mut self,
        hwnd: HWND,
        out: HDC,
        conf: &Config,
        status: &[String],
        icon: HICON,
    ) {
        #[cfg(test)]
        eprintln!("Paint window");
        let mut r = RECT::default();
        GetClientRect(hwnd, &mut r);
        let (width, height) = (r.right, r.bottom);
        if width <= 0 || height <= 0 {
            return;
        }
        let dc = CreateCompatibleDC(out);
        let bmp = CreateCompatibleBitmap(out, width, height);
        let old = SelectObject(dc, bmp);
        let g = Canvas(dc, light(conf));
        g.fill(r, BG, 0);
        self.hits.clear();
        let rail = if width < 970 { 154 } else { 178 };
        let x = rail + 18;
        let w = width - x - 20;
        let card = if height < 850 { 176 } else { 192 };
        let grid = if self.page == 0 {
            88 + conf.panels.len() as i32 * (card + 14) + 52
        } else {
            126
        };
        let gallery: Vec<_> = if self.page == 0 {
            let mut recent = conf.recent.clone();
            for panel in &conf.panels {
                if let Some(p) = &panel.file
                    && !recent.contains(p)
                {
                    recent.push(p.clone());
                }
            }
            recent.truncate(8);
            recent
        } else {
            self.files.clone()
        };
        let cols = (w / 200).clamp(2, 6);
        let rows = (gallery.len() as i32 + cols - 1) / cols;
        self.max = (match self.page {
            0 | 1 => grid + rows.max(1) * 164 + 48,
            2 => 144 + conf.panels.len() as i32 * 84,
            _ => 420,
        } - height)
            .max(0);
        self.scroll = self.scroll.clamp(0, self.max);
        let y = -self.scroll;
        g.fill(rect(0, 0, rail, height), CARD, 0);
        DrawIconEx(dc, 14, 24, icon, 32, 32, 0, null_mut(), DI_NORMAL);
        g.text(rect(51, 22, rail - 52, 36), "RustyPanel", 21, WHITE, false);
        let pages = ["Displays", "Library", "LCD models", "Settings"];
        g.text(
            rect(x, y + 18, w - 170, 45),
            pages[self.page],
            29,
            WHITE,
            false,
        );
        g.text(
            rect(16, height - 43, rail - 20, 25),
            concat!("RustyPanel ", env!("CARGO_PKG_VERSION")),
            13,
            DIM,
            false,
        );
        let mut memory = PROCESS_MEMORY_COUNTERS::default();
        if K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut memory,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ) != 0
        {
            g.text(
                rect(14, height - 148, rail - 18, 34),
                &format!(
                    "{} connected · {} MB",
                    status.iter().filter(|s| s.contains(" × ")).count(),
                    memory.WorkingSetSize / 1048576
                ),
                12,
                DIM,
                false,
            );
        }
        let mut button = |r: RECT, s: &str, primary: bool, a: Action| {
            g.fill(r, if primary { BLUE } else { BUTTON }, 15);
            g.text(r, s, 14, WHITE, true);
            self.hits.push((r, a));
        };
        for (i, name) in pages.iter().enumerate() {
            button(
                rect(12, 86 + i as i32 * 49, rail - 24, 40),
                name,
                self.page == i,
                Action::Page(i),
            );
        }
        let paused = crate::play::PAUSED.load(std::sync::atomic::Ordering::Relaxed);
        button(
            rect(12, height - 100, rail - 24, 37),
            if paused {
                "Resume playback"
            } else {
                "Pause playback"
            },
            paused,
            Action::Pause,
        );
        if self.page == 0 {
            button(
                rect(x + w - 111, y + 25, 111, 34),
                "+ Add LCD",
                true,
                Action::NewModel,
            );
            for (i, d) in conf.panels.iter().enumerate() {
                let t = y + 88 + i as i32 * (card + 14);
                if t + card < 0 {
                    continue;
                }
                let bounds = rect(x, t, w, card);
                g.fill(bounds, BUTTON, 26);
                g.fill(rect(x + 1, t + 1, w - 2, card - 2), CARD, 25);
                let split = (w / 2).min(w - 421);
                let tx = x + split;
                let tw = w - split - 14;
                let dims = screen_size(&status[i]);
                let pic = d.file.as_ref().and_then(|p| self.thumbs.get(p));
                let target = dims.unwrap_or_else(|| d.offline_size());
                let cropped = pic.zip(d.crop()).map(|(img, c)| {
                    let (x, y, w, h) = c.rect(img.dimensions(), target);
                    image::imageops::crop_imm(img, x, y, w, h).to_image()
                });
                g.photo(
                    rect(x + 18, t + 17, split - 40, card - 34),
                    cropped.as_ref().or(pic),
                    Some(target),
                    Some(if cropped.is_some() {
                        (false, 100)
                    } else {
                        (d.contain, d.scale)
                    }),
                );
                let a = t + (card - 146) / 2;
                g.text(rect(tx, a, tw - 110, 28), &d.profile.name, 20, WHITE, false);
                g.fill(
                    rect(tx, a + 39, 10, 10),
                    if dims.is_some() { 0x3bd698 } else { DIM },
                    10,
                );
                g.text(
                    rect(tx + 18, a + 31, tw - 18, 24),
                    &status[i],
                    14,
                    WHITE,
                    false,
                );
                g.text(rect(tx, a + 57, tw, 20), "Now showing", 13, DIM, false);
                g.text(
                    rect(tx, a + 76, tw - 150, 23),
                    &d.file
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .unwrap_or_default()
                        .to_string_lossy(),
                    15,
                    WHITE,
                    false,
                );
                if d.profile.protocol == crate::model::Protocol::LovingCool && d.enabled {
                    button(
                        rect(tx + tw - 106, a, 102, 27),
                        "Reconnect",
                        false,
                        Action::Reconnect(i),
                    );
                }
                button(
                    rect(tx + tw - 145, a + 68, 141, 30),
                    &if let Some(c) = d.crop() {
                        format!("Crop · {}% ▾", c.zoom)
                    } else {
                        format!(
                            "{} · {}% ▾",
                            if d.contain { "Contain" } else { "Fill" },
                            d.scale
                        )
                    },
                    false,
                    Action::Layout(i),
                );
                let b = a + 109;
                button(rect(tx, b, 78, 35), "Choose…", false, Action::Pick(i));
                button(
                    rect(tx + 84, b, 120, 35),
                    "Edit wallpaper",
                    true,
                    Action::Edit(i),
                );
                button(
                    rect(tx + 210, b, 66, 35),
                    "Rotate ▾",
                    false,
                    Action::Rotate(i),
                );
                button(
                    rect(tx + 282, b, 55, 35),
                    "Stats ▾",
                    d.stats,
                    Action::Stats(i),
                );
                button(
                    rect(tx + 343, b, tw - 343, 35),
                    if d.enabled { "Turn off" } else { "Turn on" },
                    false,
                    Action::Power(i),
                );
            }
        }
        if self.page <= 1 {
            let top = y + grid;
            if self.page == 0 {
                g.text(
                    rect(x, top - 49, w - 130, 36),
                    "Recent wallpapers",
                    19,
                    WHITE,
                    false,
                );
                button(
                    rect(x + w - 128, top - 48, 128, 33),
                    "View library",
                    false,
                    Action::Page(1),
                );
            } else {
                let dest = self
                    .target
                    .and_then(|i| conf.panels.get(i))
                    .map(|d| d.profile.name.as_str())
                    .unwrap_or("Choose on click");
                button(
                    rect(x, top - 52, (w - 452).min(280), 35),
                    &format!("Apply to · {dest} ▾"),
                    false,
                    Action::Target,
                );
                button(
                    rect(x + w - 435, top - 52, 198, 35),
                    "Import from vendor apps",
                    false,
                    Action::Vendor,
                );
                button(
                    rect(x + w - 226, top - 52, 102, 35),
                    "Add files…",
                    true,
                    Action::Add,
                );
                button(
                    rect(x + w - 113, top - 52, 113, 35),
                    "Open folder",
                    false,
                    Action::Folder,
                );
            }
            let cw = (w + 12) / cols;
            if gallery.is_empty() {
                g.text(
                    rect(x, top, w, 72),
                    "Drop images, GIFs, themes or videos here to add them to your library.",
                    15,
                    DIM,
                    true,
                );
            }
            for (i, path) in gallery.iter().enumerate() {
                let l = x + i as i32 % cols * cw;
                let t = top + i as i32 / cols * 164;
                if t > height || t + 152 < 0 {
                    continue;
                }
                let tile = rect(l, t, cw - 12, 152);
                g.fill(tile, CARD, 20);
                g.photo(
                    rect(l + 8, t + 8, cw - 28, 108),
                    self.thumbs.get(path),
                    None,
                    None,
                );
                g.text(
                    rect(l + 12, t + 118, cw - 35, 29),
                    &path.file_stem().unwrap_or_default().to_string_lossy(),
                    14,
                    WHITE,
                    false,
                );
                let names: Vec<_> = conf
                    .panels
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| d.file.as_ref() == Some(path))
                    .map(|(_, d)| d.profile.name.as_str())
                    .collect();
                if !names.is_empty() {
                    let tag = rect(l + 13, t + 89, if names.len() == 2 { 90 } else { 112 }, 22);
                    g.fill(tag, BLUE, 19);
                    g.text(
                        tag,
                        if names.len() == 2 {
                            "2 screens"
                        } else {
                            names[0]
                        },
                        12,
                        WHITE,
                        true,
                    );
                }
                self.hits.push((tile, Action::Tile(path.clone())));
            }
            g.text(rect(x,top+rows.max(1)*164,w,32),"Drag a file onto a screen to display it. Videos need FFmpeg and play the first 90 seconds.",13,DIM,false);
        } else if self.page == 2 {
            button(
                rect(x, y + 79, 145, 36),
                "+ Add model",
                true,
                Action::NewModel,
            );
            button(
                rect(x + 157, y + 79, 146, 36),
                "Import JSON",
                false,
                Action::ImportModel,
            );
            for (i, d) in conf.panels.iter().enumerate() {
                let t = y + 139 + i as i32 * 84;
                g.fill(rect(x, t, w, 71), CARD, 15);
                g.text(
                    rect(x + 16, t + 5, w - 165, 29),
                    &d.profile.name,
                    18,
                    WHITE,
                    false,
                );
                let id = d
                    .profile
                    .pid
                    .map(|v| format!("{v:04X}"))
                    .unwrap_or("Auto".into());
                g.text(
                    rect(x + 16, t + 34, w - 160, 26),
                    &format!(
                        "{:?}   ·   {:04X}:{}   ·   {} × {}",
                        d.profile.protocol, d.profile.vid, id, d.profile.width, d.profile.height
                    ),
                    14,
                    DIM,
                    false,
                );
                button(
                    rect(x + w - 122, t + 19, 109, 34),
                    "Manage ▾",
                    false,
                    Action::Model(i),
                );
            }
        } else {
            let tray = conf.values.get("close_to_tray").is_none_or(|s| s != "0");
            for (i, (label, choice, act)) in [
                (
                    "Appearance",
                    conf.values.get("theme").cloned().unwrap_or("Dark".into()),
                    Action::Theme,
                ),
                (
                    "Close to system tray",
                    if tray { "On" } else { "Off" }.into(),
                    Action::Tray,
                ),
                (
                    "Start with Windows",
                    if self.startup { "On" } else { "Off" }.into(),
                    Action::Startup,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let t = y + 92 + i as i32 * 75;
                g.fill(rect(x, t, w, 62), CARD, 15);
                g.text(rect(x + 16, t, w - 145, 62), label, 17, WHITE, false);
                button(rect(x + w - 120, t + 14, 104, 34), &choice, false, act);
            }
        }
        if self.max > 0 {
            let h = height * height / (height + self.max);
            g.fill(
                rect(width - 11, (height - h) * self.scroll / self.max, 5, h),
                DIM,
                5,
            );
        }
        #[cfg(test)]
        eprintln!("Blit window");
        BitBlt(out, 0, 0, width, height, dc, 0, 0, SRCCOPY);
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
    }
}

mod editor;
pub use editor::{EditAction, Editor};

pub fn screen_size(status: &str) -> Option<(u32, u32)> {
    let (w, h) = status.split("    ").next()?.split_once(" × ")?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    ((64..=4096).contains(&w) && (64..=4096).contains(&h)).then_some((w, h))
}
