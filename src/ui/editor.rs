#![allow(unsafe_op_in_unsafe_fn)]
use super::{BG, BUTTON, CARD, Canvas, DIM, WHITE, color, rect};
use crate::{
    model::{Crop, Display, Mount, Style},
    preview::{Frame, Preview},
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{Controls::Dialogs::*, WindowsAndMessaging::*},
};

const W: i32 = 948;
const H: i32 = 746;
const ACCENT: u32 = 0x83a4ff;
const LINE: u32 = 0x343947;
const COLORS: [u32; 7] = [
    0xbe78ff, 0x6d9cff, 0x45d7ea, 0x51d7a3, 0xffbc64, 0xff7b91, 0xf2f3f6,
];
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Crop,
    Layout,
    Stats,
}
#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Tab(Tab),
    Fit(bool),
    Scale(u32),
    Rotation(Option<u16>),
    Change,
    Cancel,
    Apply,
    Zoom,
    Minus,
    Plus,
    Center,
    Reset,
    Grid,
    Compare,
    Pan,
    Map,
    Back,
    Play,
    Next,
    Loop,
    Seek,
    Show,
    Metric(usize, usize),
    Color(u32),
    Custom,
    Opacity,
    Size,
    Position(bool),
    Defaults,
}
pub enum EditAction {
    None,
    Cancel,
    Apply,
    Change,
}

pub struct Editor {
    pub panel: usize,
    pub draft: Display,
    pub external: bool,
    pub saving: bool,
    target: Mount,
    preview: Preview,
    frame: Option<Frame>,
    error: Option<String>,
    tab: Tab,
    grid: bool,
    compare: bool,
    playing: bool,
    looping: bool,
    index: usize,
    due: Instant,
    hits: Vec<(RECT, Hit)>,
    bounds: RECT,
    drag: Option<(Hit, RECT, i32, i32, Crop)>,
}
fn inside(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}
fn fit(r: RECT, (w, h): (u32, u32)) -> RECT {
    let (aw, ah) = (r.right - r.left, r.bottom - r.top);
    let k = (aw as f64 / w as f64).min(ah as f64 / h as f64);
    let (w, h) = (
        (w as f64 * k).round().max(1.) as i32,
        (h as f64 * k).round().max(1.) as i32,
    );
    rect(r.left + (aw - w) / 2, r.top + (ah - h) / 2, w, h)
}
fn clock(ms: u64) -> String {
    format!("{:02}:{:02}", ms / 60000, ms / 1000 % 60)
}
impl Editor {
    pub fn new(panel: usize, mut draft: Display, target: Mount, external: bool) -> Self {
        draft.pattern = false;
        let mut preview = Preview::new(draft.file.clone().unwrap(), target);
        preview.request(0, &draft, false);
        Self {
            panel,
            draft,
            target,
            external,
            saving: false,
            preview,
            frame: None,
            error: None,
            tab: Tab::Crop,
            grid: false,
            compare: false,
            playing: false,
            looping: true,
            index: 0,
            due: Instant::now(),
            hits: vec![],
            bounds: RECT::default(),
            drag: None,
        }
    }
    pub fn retarget(&mut self, target: Mount) -> bool {
        if self.target == target || self.saving {
            return false;
        }
        self.target = target;
        self.frame = None;
        self.playing = false;
        self.drag = None;
        self.compare = false;
        self.preview = Preview::new(self.draft.file.clone().unwrap(), target);
        self.request();
        true
    }
    pub fn change(&mut self, path: PathBuf, original: &Display) {
        self.draft.crops.clone_from(&original.crops);
        self.draft.file = Some(path);
        *self = Self::new(self.panel, self.draft.clone(), self.target, true);
    }
    fn request(&mut self) {
        self.error = None;
        self.preview.request(self.index, &self.draft, self.compare)
    }
    pub fn poll(&mut self) -> bool {
        let mut dirty = false;
        if let Some(result) = self.preview.poll() {
            match result {
                Ok(f) => {
                    self.frame = Some(f);
                    self.error = None;
                }
                Err(e) => {
                    self.error = Some(format!("{e:#}"));
                    self.playing = false;
                }
            }
            dirty = true;
        }
        if self.playing && !self.preview.pending && Instant::now() >= self.due {
            self.step(1);
            dirty = true;
        }
        dirty
    }
    fn step(&mut self, delta: i32) {
        let Some(f) = &self.frame else { return };
        let t = &f.timeline;
        let n = t.len();
        if n < 2 {
            return;
        }
        if self.playing && !self.looping && self.index + 1 >= n {
            self.playing = false;
            return;
        }
        self.index = (self.index as i32 + delta).rem_euclid(n as i32) as usize;
        let delay = t.times[self.index + 1] - t.times[self.index];
        self.due = Instant::now() + Duration::from_millis(delay.max(20));
        self.request()
    }
    fn point(&self, x: i32, y: i32) -> (i32, i32) {
        let r = self.bounds;
        (
            (x - r.left) * W / (r.right - r.left).max(1),
            (y - r.top) * H / (r.bottom - r.top).max(1),
        )
    }
    fn hit(&self, x: i32, y: i32) -> Option<(RECT, Hit)> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| inside(*r, x, y))
            .copied()
    }
    fn update_crop(&mut self, mut crop: Crop) {
        if let Some(f) = &self.frame {
            crop.constrain(f.source, self.target.canvas(self.draft.profile.rotation));
            self.draft.set_crop(Some(crop));
            self.request();
        }
    }
    pub fn zoom(&mut self, delta: i32) {
        if self.saving {
            return;
        }
        let mut c = self.draft.crop().unwrap_or_default();
        c.zoom = (c.zoom as i32 + delta).clamp(100, 300) as u32;
        self.update_crop(c)
    }
    pub fn down(&mut self, x: i32, y: i32) -> bool {
        if self.saving {
            return false;
        }
        let (x, y) = self.point(x, y);
        let Some((r, h)) = self.hit(x, y) else {
            return false;
        };
        if !matches!(
            h,
            Hit::Zoom | Hit::Seek | Hit::Opacity | Hit::Size | Hit::Pan | Hit::Map | Hit::Compare
        ) {
            return false;
        }
        let c = self.draft.crop().unwrap_or_default();
        self.drag = Some((h, r, x, y, c));
        if h == Hit::Compare {
            self.compare = true;
            self.request();
        } else if h != Hit::Pan && h != Hit::Map {
            self.motion(x, y);
        }
        true
    }
    pub fn moved(&mut self, x: i32, y: i32) -> bool {
        if self.drag.is_none() {
            return false;
        }
        let (x, y) = self.point(x, y);
        self.motion(x, y);
        true
    }
    fn motion(&mut self, x: i32, y: i32) {
        let Some((h, r, x0, y0, mut c)) = self.drag else {
            return;
        };
        let (w, hgt) = (r.right - r.left, r.bottom - r.top);
        let q = ((x - r.left) as f64 / w as f64).clamp(0., 1.);
        match h {
            Hit::Pan | Hit::Map => {
                let Some(f) = &self.frame else { return };
                let (sw, sh) = f.source;
                let (_, _, cw, ch) =
                    c.rect(f.source, self.target.canvas(self.draft.profile.rotation));
                let delta = ((x - x0) as f64 / w as f64, (y - y0) as f64 / hgt as f64);
                let (dx, dy) = if h == Hit::Pan {
                    self.target
                        .source_delta(self.draft.profile.rotation, delta.0, delta.1)
                } else {
                    delta
                };
                let (sx, sy) = if h == Hit::Pan {
                    (-(cw as f64) / sw as f64, -(ch as f64) / sh as f64)
                } else {
                    (1., 1.)
                };
                c.x = (c.x as f64 + 1e6 * sx * dx).clamp(0., 1e6) as u32;
                c.y = (c.y as f64 + 1e6 * sy * dy).clamp(0., 1e6) as u32;
                self.update_crop(c);
                return;
            }
            Hit::Zoom => {
                c.zoom = 100 + (q * 200.).round() as u32;
                self.update_crop(c);
                return;
            }
            Hit::Seek => {
                let Some(f) = &self.frame else { return };
                self.playing = false;
                self.index = f
                    .timeline
                    .index((q * *f.timeline.times.last().unwrap() as f64) as u64);
            }
            Hit::Opacity => self.draft.style.opacity = (q * 100.).round() as u8,
            Hit::Size => self.draft.size = 40 + (q * 32.).round() as u32 * 5,
            _ => return,
        }
        self.request();
    }
    pub fn release(&mut self) -> bool {
        if self.compare {
            self.compare = false;
            self.request();
        }
        self.drag.take().is_some()
    }
    pub unsafe fn click(&mut self, hwnd: HWND, x: i32, y: i32) -> EditAction {
        if self.release() || self.saving {
            return EditAction::None;
        }
        let (x, y) = self.point(x, y);
        let Some((_, hit)) = self.hit(x, y) else {
            return EditAction::None;
        };
        let d = &mut self.draft;
        match hit {
            Hit::Cancel => return EditAction::Cancel,
            Hit::Apply if self.error.is_none() && self.frame.is_some() => return EditAction::Apply,
            Hit::Change => return EditAction::Change,
            Hit::Tab(tab) => self.tab = tab,
            Hit::Fit(contain) => {
                d.contain = contain;
                d.set_crop(None);
                self.request();
            }
            Hit::Scale(scale) => {
                d.scale = scale;
                d.set_crop(None);
                self.request();
            }
            Hit::Rotation(rotation) => {
                d.profile.rotation = rotation;
                self.request();
            }
            Hit::Grid => self.grid = !self.grid,
            Hit::Minus => self.zoom(-5),
            Hit::Plus => self.zoom(5),
            Hit::Reset => {
                d.set_crop(None);
                self.request()
            }
            Hit::Center => {
                let zoom = d.crop().unwrap_or_default().zoom;
                self.update_crop(Crop {
                    zoom,
                    ..Default::default()
                });
            }
            Hit::Play => {
                self.playing = !self.playing;
                if self.playing
                    && self
                        .frame
                        .as_ref()
                        .is_some_and(|f| self.index + 1 >= f.timeline.len())
                {
                    self.index = 0;
                    self.request();
                }
                self.due = Instant::now() + Duration::from_millis(100);
            }
            Hit::Next | Hit::Back => {
                self.playing = false;
                self.step(if hit == Hit::Next { 1 } else { -1 })
            }
            Hit::Loop => self.looping = !self.looping,
            Hit::Show => {
                d.stats = !d.stats;
                self.request();
            }
            Hit::Metric(row, col) => {
                let m = if row == 0 {
                    &mut d.style.cpu
                } else {
                    &mut d.style.gpu
                };
                let field = match col {
                    0 => &mut m.enabled,
                    1 => &mut m.temperature,
                    2 => &mut m.usage,
                    _ => &mut m.bar,
                };
                *field = !*field;
                self.request();
            }
            Hit::Color(c) => {
                d.style.accent = c;
                self.request();
            }
            Hit::Custom => {
                let mut colors = [0u32; 16];
                let mut dialog = CHOOSECOLORW {
                    lStructSize: size_of::<CHOOSECOLORW>() as u32,
                    hwndOwner: hwnd,
                    rgbResult: color(d.style.accent),
                    lpCustColors: colors.as_mut_ptr(),
                    Flags: CC_RGBINIT | CC_FULLOPEN,
                    ..Default::default()
                };
                if ChooseColorW(&mut dialog) != 0 {
                    d.style.accent = color(dialog.rgbResult);
                    self.request();
                }
            }
            Hit::Position(top) => {
                d.top = top;
                self.request();
            }
            Hit::Defaults => {
                d.style = Style::default();
                d.stats = true;
                d.size = 100;
                d.top = false;
                self.request();
            }
            _ => (),
        }
        EditAction::None
    }
}

unsafe fn stroke(g: &Canvas, c: u32, points: &[(i32, i32)]) {
    let pen = CreatePen(PS_SOLID, 2, color(c));
    let old = SelectObject(g.0, pen);
    MoveToEx(g.0, points[0].0, points[0].1, std::ptr::null_mut());
    for &(x, y) in &points[1..] {
        LineTo(g.0, x, y);
    }
    SelectObject(g.0, old);
    DeleteObject(pen);
}
struct Controls<'a> {
    g: &'a Canvas,
    hits: &'a mut Vec<(RECT, Hit)>,
}
impl Controls<'_> {
    unsafe fn button(&mut self, r: RECT, s: &str, hit: Hit, on: bool) {
        self.g.fill(r, if on { ACCENT } else { BUTTON }, 13);
        self.g.text(r, s, 14, if on { BG } else { WHITE }, true);
        self.hits.push((r, hit))
    }
    unsafe fn slider(&mut self, r: RECT, value: f64, hit: Hit) {
        let cy = (r.top + r.bottom) / 2;
        let w = r.right - r.left;
        let pos = (value.clamp(0., 1.) * w as f64).round() as i32;
        self.g.fill(rect(r.left, cy - 2, w, 5), 0x434a5b, 5);
        if pos > 0 {
            self.g.fill(rect(r.left, cy - 2, pos, 5), ACCENT, 5)
        }
        self.g
            .fill(rect(r.left + pos - 7, cy - 7, 14, 14), WHITE, 14);
        self.hits.push((r, hit));
    }
    unsafe fn toggle(&mut self, y: i32, name: &str, enabled: bool, h: Hit) {
        let g = self.g;
        let r = rect(616, y, 306, 32);
        g.text(r, name, 15, WHITE, false);
        g.fill(
            rect(886, y + 6, 36, 20),
            if enabled { ACCENT } else { 0x484f60 },
            20,
        );
        g.fill(
            rect(if enabled { 906 } else { 890 }, y + 10, 12, 12),
            if enabled { BG } else { WHITE },
            12,
        );
        self.hits.push((r, h));
    }
    unsafe fn layout(&mut self, d: &Display, mount: Mount) {
        let g = self.g;
        let custom = d.crop().is_some();
        g.text(rect(616, 146, 306, 26), "Wallpaper fit", 16, WHITE, false);
        for (x, label, contain) in [(616, "Fill", false), (774, "Contain", true)] {
            self.button(
                rect(x, 184, 148, 36),
                label,
                Hit::Fit(contain),
                !custom && d.contain == contain,
            );
        }
        let note = if custom {
            "Changing fit or size clears this custom crop."
        } else if d.contain {
            "Keep the whole picture inside the screen."
        } else {
            "Fill the screen and trim any overflow."
        };
        g.text(rect(616, 226, 306, 25), note, 13, DIM, false);
        g.fill(rect(616, 266, 306, 1), LINE, 0);
        g.text(rect(616, 282, 220, 26), "Wallpaper size", 16, WHITE, false);
        let size = if custom {
            "Custom".into()
        } else {
            format!("{}%", d.scale)
        };
        g.text(rect(842, 282, 80, 26), &size, 14, ACCENT, true);
        for (i, value) in [25, 35, 50, 65, 75, 85, 100].into_iter().enumerate() {
            let i = i as i32;
            let r = if i < 4 {
                rect(616 + i * 79, 322, 69, 35)
            } else {
                rect(616 + (i - 4) * 105, 365, 96, 35)
            };
            self.button(
                r,
                &format!("{value}%"),
                Hit::Scale(value),
                !custom && d.scale == value,
            );
        }
        g.fill(rect(616, 426, 306, 1), LINE, 0);
        g.text(
            rect(616, 444, 306, 26),
            "Display rotation",
            16,
            WHITE,
            false,
        );
        let auto = mount
            .auto
            .map_or_else(|| "Automatic".to_owned(), |a| format!("Automatic · {a}°"));
        self.button(
            rect(616, 485, 306, 36),
            &auto,
            Hit::Rotation(None),
            d.profile.rotation.is_none(),
        );
        for (i, angle) in [0, 90, 180, 270].into_iter().enumerate() {
            self.button(
                rect(616 + i as i32 * 79, 530, 69, 36),
                &format!("{angle}°"),
                Hit::Rotation(Some(angle)),
                d.profile.rotation == Some(angle),
            );
        }
        let info = if mount.auto.is_some() {
            "Automatic uses the angle reported by the LCD."
        } else {
            "Offline preview assumes a 0° mounting angle."
        };
        g.text(rect(616, 578, 306, 28), info, 13, DIM, false);
        self.button(
            rect(616, 622, 306, 36),
            "Adjust crop",
            Hit::Tab(Tab::Crop),
            false,
        );
    }
    unsafe fn stats(&mut self, d: &Display) {
        let g = self.g;
        self.toggle(144, "Show stats", d.stats, Hit::Show);
        let active = self.hits.len();
        g.fill(rect(616, 190, 306, 1), LINE, 0);
        let xs = [625, 733, 809, 886];
        for (x, label) in xs[1..].iter().zip(["Temperature", "Usage", "Bar"]) {
            g.text(rect(*x - 48, 202, 96, 24), label, 12, DIM, true)
        }
        for (i, (label, m)) in [("CPU", d.style.cpu), ("GPU", d.style.gpu)]
            .into_iter()
            .enumerate()
        {
            let y = 245 + i as i32 * 37;
            g.text(rect(641, y - 14, 54, 28), label, 14, WHITE, false);
            for (j, value) in [m.enabled, m.temperature, m.usage, m.bar]
                .into_iter()
                .enumerate()
            {
                let x = xs[j];
                let r = rect(x - 9, y - 9, 18, 18);
                let enabled = d.stats && (m.enabled || j == 0);
                g.fill(r, if value && enabled { ACCENT } else { LINE }, 6);
                if value {
                    stroke(
                        g,
                        if enabled { BG } else { DIM },
                        &[(x - 5, y), (x - 2, y + 4), (x + 6, y - 5)],
                    )
                } else {
                    g.fill(rect(x - 7, y - 7, 14, 14), BG, 4)
                }
                if enabled {
                    self.hits.push((
                        rect(x - 15, y - 15, if j == 0 { 77 } else { 30 }, 30),
                        Hit::Metric(i, j),
                    ))
                }
            }
        }
        g.fill(rect(616, 312, 306, 1), LINE, 0);
        g.text(rect(616, 326, 175, 24), "Accent color", 15, WHITE, false);
        g.text(
            rect(852, 326, 71, 24),
            &format!("#{:06X}", d.style.accent),
            13,
            ACCENT,
            true,
        );
        for (i, col) in COLORS.into_iter().chain([d.style.accent]).enumerate() {
            let x = 616 + i as i32 * 39;
            let r = rect(x, 362, 27, 27);
            let custom = i == 7;
            if if custom {
                !COLORS.contains(&col)
            } else {
                d.style.accent == col
            } {
                g.fill(rect(x - 4, 358, 35, 35), WHITE, 35);
                g.fill(rect(x - 2, 360, 31, 31), CARD, 31)
            }
            g.fill(
                r,
                if custom && COLORS.contains(&col) {
                    BUTTON
                } else {
                    col
                },
                27,
            );
            if custom {
                g.text(r, "+", 19, WHITE, true)
            }
            self.hits
                .push((r, if custom { Hit::Custom } else { Hit::Color(col) }))
        }
        for (y, label, value, min, max, h) in [
            (
                402,
                "Background opacity",
                d.style.opacity as u32,
                0,
                100,
                Hit::Opacity,
            ),
            (472, "Size", d.size, 40, 200, Hit::Size),
        ] {
            g.text(rect(616, y, 230, 25), label, 15, WHITE, false);
            g.text(rect(862, y, 60, 25), &format!("{value}%"), 14, ACCENT, true);
            self.slider(
                rect(618, y + 28, 300, 26),
                (value - min) as f64 / (max - min) as f64,
                h,
            );
        }
        g.text(rect(616, 545, 113, 35), "Position", 15, WHITE, false);
        self.button(rect(742, 545, 85, 35), "Top", Hit::Position(true), d.top);
        self.button(
            rect(832, 545, 90, 35),
            "Bottom",
            Hit::Position(false),
            !d.top,
        );
        if !d.stats {
            self.hits.truncate(active);
            g.text(
                rect(616, 586, 306, 26),
                "Enable stats to adjust the overlay",
                13,
                DIM,
                true,
            );
        }
        g.fill(rect(616, 615, 306, 1), LINE, 0);
        self.button(
            rect(616, 628, 306, 35),
            "Restore default stats",
            Hit::Defaults,
            false,
        )
    }
    unsafe fn crop(
        &mut self,
        d: &Display,
        f: Option<&Frame>,
        target: (u32, u32),
        grid: bool,
        compare: bool,
    ) {
        let g = self.g;
        g.text(
            rect(616, 146, 207, 25),
            &d.file
                .as_ref()
                .unwrap()
                .file_name()
                .unwrap_or_default()
                .to_string_lossy(),
            16,
            WHITE,
            false,
        );
        self.button(rect(832, 149, 90, 34), "Change…", Hit::Change, false);
        let c = d.crop().unwrap_or_default();
        let box_r = rect(616, 204, 306, 200);
        g.fill(box_r, BG, 12);
        if let Some(f) = f {
            let (w, h) = f.source;
            let t = &f.timeline;
            let desc = if t.len() > 1 {
                format!("{} frames", t.len())
            } else {
                "Still image".into()
            };
            g.text(
                rect(616, 170, 213, 22),
                &format!("{w} × {h} · {desc}"),
                13,
                DIM,
                false,
            );
            let r = fit(box_r, f.source);
            let (dw, dh) = (r.right - r.left, r.bottom - r.top);
            let (x, y, cw, ch) = if d.crop().is_none() && d.contain {
                (0, 0, w, h)
            } else {
                c.rect(f.source, target)
            };
            let (x, y, cw, ch) = (
                x as i32 * dw / w as i32,
                y as i32 * dh / h as i32,
                cw as i32 * dw / w as i32,
                ch as i32 * dh / h as i32,
            );
            let mut shade = f.thumb.clone();
            let (sw, sh) = shade.dimensions();
            for (i, j, px) in shade.enumerate_pixels_mut() {
                let a = (i * dw as u32 / sw) as i32;
                let b = (j * dh as u32 / sh) as i32;
                if a < x || a >= x + cw || b < y || b >= y + ch {
                    for v in &mut px.0[..3] {
                        *v = (*v as u16 * 43 / 100) as u8;
                    }
                }
            }
            g.photo(r, Some(&shade), None, None);
            let left = r.left + x;
            let top = r.top + y;
            for x in [left, left + cw - 2] {
                g.fill(rect(x, top, 2, ch), WHITE, 0);
            }
            for y in [top, top + ch - 2] {
                g.fill(rect(left, y, cw, 2), WHITE, 0);
            }
            self.hits.push((r, Hit::Map));
        }
        g.text(rect(616, 419, 218, 31), "Zoom", 15, WHITE, false);
        g.fill(rect(862, 419, 60, 31), BG, 9);
        g.text(
            rect(862, 419, 60, 31),
            &format!("{}%", c.zoom),
            14,
            WHITE,
            true,
        );
        for (x, s, h) in [(608, "−", Hit::Minus), (894, "+", Hit::Plus)] {
            let r = rect(x, 455, 34, 35);
            g.text(r, s, 19, DIM, true);
            self.hits.push((r, h));
        }
        self.slider(
            rect(653, 455, 231, 35),
            (c.zoom - 100) as f64 / 200.,
            Hit::Zoom,
        );
        self.button(rect(616, 503, 148, 36), "Center", Hit::Center, false);
        self.button(rect(774, 503, 148, 36), "Reset crop", Hit::Reset, false);
        g.fill(rect(616, 562, 306, 1), LINE, 0);
        self.toggle(576, "Show grid", grid, Hit::Grid);
        self.button(
            rect(616, 625, 306, 37),
            "Hold to compare",
            Hit::Compare,
            compare,
        )
    }
}
impl Editor {
    pub unsafe fn paint(&mut self, hwnd: HWND, out: HDC, icon: HICON) {
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client);
        if client.right <= 0 || client.bottom <= 0 {
            return;
        }
        let dc = CreateCompatibleDC(out);
        let bmp = CreateCompatibleBitmap(out, W, H);
        let old = SelectObject(dc, bmp);
        let g = Canvas(dc, false);
        g.fill(rect(0, 0, W, H), CARD, 0);
        DrawIconEx(dc, 24, 20, icon, 32, 32, 0, std::ptr::null_mut(), DI_NORMAL);
        g.text(rect(65, 0, 136, 72), "RustyPanel", 20, WHITE, false);
        g.fill(rect(205, 23, 1, 26), LINE, 0);
        g.text(rect(222, 0, 200, 72), "Edit wallpaper", 18, WHITE, false);
        g.text(
            rect(464, 0, 340, 72),
            &self.draft.profile.name,
            14,
            WHITE,
            true,
        );
        let dims = rect(818, 21, 104, 30);
        g.fill(dims, BUTTON, 10);
        g.text(
            dims,
            &format!("{} × {}", self.target.size.0, self.target.size.1),
            13,
            WHITE,
            true,
        );
        g.fill(rect(0, 72, 592, 540), 0x101219, 0);
        for y in (80..612).step_by(14) {
            for x in (7..590).step_by(14) {
                SetPixelV(dc, x, y, color(0x272b34));
            }
        }
        for y in [71, 612, 672] {
            g.fill(rect(0, y, if y == 612 { 592 } else { W }, 1), LINE, 0);
        }
        g.fill(rect(592, 72, 1, 600), LINE, 0);
        self.hits.clear();
        let mut ui = Controls {
            g: &g,
            hits: &mut self.hits,
        };
        let r = fit(rect(26, 102, 540, 480), self.target.size);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if let Some(f) = &self.frame {
            g.photo(r, Some(&f.screen), None, None);
            ui.hits.push((r, Hit::Pan));
            if self.grid && !self.compare && self.tab == Tab::Crop {
                for i in [1, 2] {
                    g.fill(rect(r.left + i * w / 3, r.top, 1, h), WHITE, 0);
                    g.fill(rect(r.left, r.top + i * h / 3, w, 1), WHITE, 0);
                }
            }
            for (x, dx) in [(r.left - 5, 0), (r.right + 3, -13)] {
                for (y, dy) in [(r.top - 5, 0), (r.bottom + 3, -13)] {
                    g.fill(rect(x + dx, y, 15, 2), WHITE, 0);
                    g.fill(rect(x, y + dy, 2, 15), WHITE, 0);
                }
            }
            let t = &f.timeline;
            if t.len() > 1 {
                for (x, k) in [
                    (35, Hit::Back),
                    (74, Hit::Play),
                    (113, Hit::Next),
                    (559, Hit::Loop),
                ] {
                    if k == Hit::Loop {
                        let c = if self.looping { ACCENT } else { DIM };
                        stroke(
                            &g,
                            c,
                            &[(x - 8, 640), (x - 8, 637), (x + 6, 637), (x + 3, 634)],
                        );
                        stroke(&g, c, &[(x + 6, 637), (x + 3, 640)]);
                        stroke(
                            &g,
                            c,
                            &[(x + 8, 642), (x + 8, 645), (x - 6, 645), (x - 3, 648)],
                        );
                        stroke(&g, c, &[(x - 6, 645), (x - 3, 642)]);
                    } else if k == Hit::Play && self.playing {
                        for a in [-5, 2] {
                            g.fill(rect(x + a, 634, 4, 15), WHITE, 0)
                        }
                    } else {
                        let dir = if k == Hit::Back { -1 } else { 1 };
                        let center = if k == Hit::Play { x + 2 } else { x };
                        for j in -7i32..=7 {
                            let n = (8 - j.abs()) * 3 / 2;
                            g.fill(
                                rect(center + if dir == 1 { -6 } else { 6 - n }, 641 + j, n, 1),
                                WHITE,
                                0,
                            );
                        }
                        if k != Hit::Play {
                            g.fill(rect(x + dir * 8 - 1, 634, 2, 15), WHITE, 0)
                        }
                    }
                    ui.hits.push((rect(x - 19, 621, 38, 40), k));
                }
                let total = *t.times.last().unwrap();
                let now = t.times[self.index];
                ui.slider(
                    rect(148, 622, 274, 40),
                    now as f64 / total.max(1) as f64,
                    Hit::Seek,
                );
                g.text(
                    rect(433, 622, 105, 40),
                    &format!("{} / {}", clock(now), clock(total)),
                    13,
                    WHITE,
                    true,
                );
            } else {
                g.text(rect(0, 612, 592, 60), "Still image", 14, DIM, true);
            }
        } else {
            g.text(r, "Loading preview…", 16, DIM, true)
        }
        if let Some(err) = &self.error {
            g.fill(rect(12, 280, 568, 74), CARD, 10);
            g.text(rect(20, 280, 552, 74), err, 14, 0xff9d95, true);
        }
        for (x, s, tab) in [
            (606, "Crop", Tab::Crop),
            (715, "Layout", Tab::Layout),
            (824, "Stats", Tab::Stats),
        ] {
            let b = rect(x, 72, 108, 56);
            let on = self.tab == tab;
            let c = if on { ACCENT } else { DIM };
            let l = x + 21;
            if tab == Tab::Layout {
                stroke(
                    &g,
                    c,
                    &[
                        (l - 8, 93),
                        (l + 8, 93),
                        (l + 8, 107),
                        (l - 8, 107),
                        (l - 8, 93),
                    ],
                );
                stroke(&g, c, &[(l - 2, 93), (l - 2, 107)]);
            } else if tab == Tab::Crop {
                stroke(&g, c, &[(l - 5, 91), (l - 5, 105), (l + 9, 105)]);
                stroke(&g, c, &[(l - 9, 95), (l + 5, 95), (l + 5, 109)]);
            } else {
                stroke(
                    &g,
                    c,
                    &[
                        (l - 9, 100),
                        (l - 5, 100),
                        (l - 2, 92),
                        (l + 2, 108),
                        (l + 5, 100),
                        (l + 9, 100),
                    ],
                );
            }
            g.text(rect(x + 26, 72, 79, 56), s, 16, c, true);
            if on {
                g.fill(rect(x, 125, 108, 3), ACCENT, 3);
            }
            ui.hits.push((b, Hit::Tab(tab)));
        }
        if self.tab == Tab::Layout {
            ui.layout(&self.draft, self.target)
        } else if self.tab == Tab::Stats {
            ui.stats(&self.draft)
        } else {
            ui.crop(
                &self.draft,
                self.frame.as_ref(),
                self.target.canvas(self.draft.profile.rotation),
                self.grid,
                self.compare,
            )
        }
        let hint = if self.saving {
            "Importing wallpaper…"
        } else if self.tab == Tab::Layout {
            "Fit, size and rotation are saved for this display"
        } else if self.tab == Tab::Stats {
            "Sample readings · Live sensors are used on the LCD"
        } else if self.compare {
            "Original framing"
        } else {
            "Drag to reposition · Scroll to zoom"
        };
        g.text(rect(26, 673, 650, 72), hint, 14, DIM, false);
        ui.button(rect(707, 690, 94, 38), "Cancel", Hit::Cancel, false);
        ui.button(
            rect(812, 690, 110, 38),
            "Apply",
            Hit::Apply,
            self.frame.is_some() && self.error.is_none() && !self.saving,
        );
        let bounds = if client.right >= W && client.bottom >= H {
            rect((client.right - W) / 2, (client.bottom - H) / 2, W, H)
        } else {
            fit(client, (W as u32, H as u32))
        };
        self.bounds = bounds;
        // Fill only the margins, keeping the live preview double-buffered.
        let outer = Canvas(out, false);
        if bounds.left > 0 {
            outer.fill(rect(0, 0, bounds.left, client.bottom), BG, 0)
        }
        if bounds.right < client.right {
            outer.fill(
                rect(bounds.right, 0, client.right - bounds.right, client.bottom),
                BG,
                0,
            )
        }
        if bounds.top > 0 {
            outer.fill(rect(0, 0, client.right, bounds.top), BG, 0)
        }
        if bounds.bottom < client.bottom {
            outer.fill(
                rect(
                    0,
                    bounds.bottom,
                    client.right,
                    client.bottom - bounds.bottom,
                ),
                BG,
                0,
            )
        }
        SetStretchBltMode(out, HALFTONE);
        SetBrushOrgEx(out, 0, 0, std::ptr::null_mut());
        StretchBlt(
            out,
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            dc,
            0,
            0,
            W,
            H,
            SRCCOPY,
        );
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
    }
}

#[test]
fn layout_actions_only_modify_the_draft() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("scene.png");
    image::RgbImage::new(120, 80).save(&file).unwrap();
    let mut original = Display::from(crate::model::Profile::builtins().remove(0));
    original.file = Some(file);
    original.set_crop(Some(Crop::default()));
    let mut editor = Editor::new(0, original.clone(), original.offline_mount(), false);
    editor.bounds = rect(0, 0, W, H);
    let mut select = |action| {
        editor.hits = vec![(rect(0, 0, 10, 10), action)];
        unsafe {
            editor.click(std::ptr::null_mut(), 5, 5);
        }
        editor.draft.clone()
    };
    let rotated = select(Hit::Rotation(Some(90)));
    assert_eq!(rotated.profile.rotation, Some(90));
    assert_eq!(rotated.crop(), original.crop());
    let contained = select(Hit::Fit(true));
    assert!(contained.contain && contained.crop().is_none());
    let smaller = select(Hit::Scale(65));
    assert!(smaller.contain && smaller.scale == 65);
    assert!(!select(Hit::Fit(false)).contain);
    assert_eq!(select(Hit::Rotation(None)).profile.rotation, None);
    assert!(original.crop().is_some() && !original.contain && original.scale == 100);
}
