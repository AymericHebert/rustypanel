#![allow(unsafe_op_in_unsafe_fn)]
use crate::portable::{Config, NAMES};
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
    Rotate(usize),
    Stats,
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
struct Canvas(HDC);
impl Canvas {
    unsafe fn fill(&self, r: RECT, c: u32, radius: i32) {
        let brush = CreateSolidBrush(color(c));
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
        SetTextColor(self.0, color(c));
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
    unsafe fn photo(&self, r: RECT, pic: Option<&image::RgbaImage>, aspect: Option<(u32, u32)>) {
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
        let g = Canvas(dc);
        g.fill(r, BG, 0);
        self.hits.clear();
        let x = 22;
        let w = width - 2 * x;
        let card = if height < 850 { 166 } else { 202 };
        let grid = 88 + 2 * (card + 14) + 60;
        let cols = (w / 214).max(3);
        let rows = (self.files.len() as i32 + cols - 1) / cols;
        self.max = (grid + rows.max(1) * 164 + 48 - height).max(0);
        self.scroll = self.scroll.clamp(0, self.max);
        let y = -self.scroll;
        DrawIconEx(dc, x, y + 22, icon, 40, 40, 0, null_mut(), DI_NORMAL);
        g.text(
            rect(x + 54, y + 10, w - 180, 36),
            "RustyPanel",
            27,
            WHITE,
            false,
        );
        g.text(
            rect(x + 55, y + 44, w - 180, 24),
            "Wallpapers for your LOVINGCOOL and Thermalright screens",
            14,
            DIM,
            false,
        );
        let mut info = PROCESS_MEMORY_COUNTERS::default();
        if K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut info,
            size_of::<PROCESS_MEMORY_COUNTERS>() as _,
        ) != 0
        {
            let pill = rect(x + w - 112, y + 29, 112, 26);
            g.fill(pill, CARD, 24);
            g.text(
                pill,
                &format!("{} MB RAM", info.WorkingSetSize / 1048576),
                13,
                DIM,
                true,
            );
        }
        let mut button = |r: RECT, s: &str, primary: bool, a: Action| {
            g.fill(r, if primary { BLUE } else { BUTTON }, 15);
            g.text(r, s, 14, WHITE, true);
            self.hits.push((r, a));
        };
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
            let dims = status[i]
                .split("    ")
                .next()
                .and_then(|s| s.split_once(" × "))
                .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
            let pic = d.file.as_ref().and_then(|p| self.thumbs.get(p));
            g.photo(
                rect(x + 18, t + 17, split - 40, card - 34),
                pic,
                dims.or_else(|| pic.map(|p| p.dimensions())),
            );
            let a = t + (card - 146) / 2;
            g.text(rect(tx, a, tw, 28), NAMES[i], 21, WHITE, false);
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
                rect(tx, a + 76, tw, 23),
                &d.file
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .unwrap_or_default()
                    .to_string_lossy(),
                15,
                WHITE,
                false,
            );
            if i == 0 && d.enabled {
                button(
                    rect(tx + tw - 106, a, 102, 27),
                    "Reconnect",
                    false,
                    Action::Reconnect(i),
                );
            }
            let b = a + 109;
            button(rect(tx, b, 116, 35), "Choose file…", true, Action::Pick(i));
            button(
                rect(tx + 125, b, 87, 35),
                "Rotate ▾",
                false,
                Action::Rotate(i),
            );
            if i == 0 {
                button(rect(tx + 221, b, 82, 35), "Stats ▾", d.stats, Action::Stats);
            }
            button(
                rect(tx + if i == 0 { 312 } else { 221 }, b, 86, 35),
                if d.enabled { "Turn off" } else { "Turn on" },
                false,
                Action::Power(i),
            );
        }
        let top = y + grid;
        g.text(rect(x, top - 52, 81, 35), "Library", 19, WHITE, false);
        g.text(
            rect(x + 85, top - 52, w - 533, 35),
            &format!(
                "{} wallpapers  ·  Click one to choose a screen",
                self.files.len()
            ),
            13,
            DIM,
            false,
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
        let cw = (w + 12) / cols;
        if self.files.is_empty() {
            g.text(
                rect(x, top, w, 72),
                "Drop images, GIFs, themes or videos here to add them to your library.",
                15,
                DIM,
                true,
            );
        }
        for (i, path) in self.files.iter().enumerate() {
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
                .map(|(i, _)| NAMES[i])
                .collect();
            if !names.is_empty() {
                let tag = rect(l + 13, t + 89, if names.len() == 2 { 90 } else { 112 }, 22);
                g.fill(tag, BLUE, 19);
                g.text(
                    tag,
                    if names.len() == 2 {
                        "Both screens"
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
