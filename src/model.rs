use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Protocol {
    #[default]
    LovingCool,
    Thermalright,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub protocol: Protocol,
    pub vid: u16,
    pub pid: Option<u16>,
    pub width: u32,
    pub height: u32,
    pub rotation: Option<u16>,
}
impl Profile {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.name.trim().is_empty() && self.name.len() <= 96,
            "Enter a model name (up to 96 bytes)"
        );
        ensure!(
            (64..=4096).contains(&self.width) && (64..=4096).contains(&self.height),
            "Use dimensions between 64 and 4096"
        );
        ensure!(
            matches!(self.rotation, None | Some(0 | 90 | 180 | 270)),
            "Invalid rotation"
        );
        ensure!(
            self.vid > 0 && self.pid.is_some(),
            "Choose an exact USB device ID"
        );
        Ok(())
    }
    pub fn builtins() -> Vec<Self> {
        vec![
            Self {
                name: "LOVINGCOOL AIO".into(),
                protocol: Protocol::LovingCool,
                vid: 0x33c3,
                pid: None,
                width: 2400,
                height: 1080,
                rotation: None,
            },
            Self {
                name: "Thermalright Trofeo Vision".into(),
                protocol: Protocol::Thermalright,
                vid: 0x416,
                pid: Some(0x5408),
                width: 1920,
                height: 462,
                rotation: None,
            },
        ]
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    pub crops: std::collections::BTreeMap<PathBuf, Crop>,
    pub style: Style,
    pub profile: Profile,
    pub file: Option<PathBuf>,
    pub enabled: bool,
    pub stats: bool,
    pub top: bool,
    pub size: u32,
    pub interval: u64,
    pub min_frame: Option<u64>,
    pub anim_percent: Option<u32>,
    pub contain: bool,
    pub scale: u32,
    pub exclude: Vec<(u16, u16)>,
    pub pattern: bool,
    pub reconnect: u64,
    pub argus_path: Option<PathBuf>,
    pub port: Option<String>,
}
impl From<Profile> for Display {
    fn from(profile: Profile) -> Self {
        Self {
            profile,
            crops: Default::default(),
            style: Style::default(),
            file: None,
            enabled: true,
            stats: false,
            top: false,
            size: 80,
            interval: 1000,
            min_frame: None,
            anim_percent: None,
            contain: false,
            scale: 100,
            exclude: vec![],
            pattern: false,
            reconnect: 0,
            argus_path: None,
            port: None,
        }
    }
}
pub fn command(id: u8) -> [u8; 7] {
    let [a, b] = (262u16 + id as u16).to_le_bytes();
    [85, 170, 7, 0, id, a, b]
}
pub fn packet(data: &[u8], kind: &Protocol, modern: bool) -> Vec<u8> {
    let size = (data.len() as u32).to_le_bytes();
    if *kind == Protocol::LovingCool {
        if !modern {
            return data.to_vec();
        }
        let mut out = size.to_vec();
        out.extend(data);
        let sum = out.iter().fold(0u16, |a, &b| a.wrapping_add(b as u16));
        out.extend(sum.to_le_bytes());
        return out;
    }
    // Thermalright expects a final empty chunk for exact multiples of 496.
    let n = data.len() / 496 + 1;
    let mut out = vec![0; n.div_ceil(4) * 2048];
    for i in 0..n {
        let p = &mut out[i * 512..][..512];
        let len = (data.len() - i * 496).min(496);
        p[..2].copy_from_slice(&[1, 255]);
        p[2..6].copy_from_slice(&size);
        p[6..8].copy_from_slice(&(len as u16).to_le_bytes());
        p[8] = 1;
        p[9..11].copy_from_slice(&(n as u16).to_le_bytes());
        p[11..13].copy_from_slice(&(i as u16).to_le_bytes());
        p[16..16 + len].copy_from_slice(&data[i * 496..][..len]);
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn serial() {
        assert_eq!(command(6), [85, 170, 7, 0, 6, 12, 1]);
        assert_eq!(
            packet(&[255, 216], &Protocol::LovingCool, true),
            [2, 0, 0, 0, 255, 216, 217, 1]
        );
    }
    #[test]
    fn chunks() {
        for len in [1, 495, 496, 497, 1984, 300000] {
            let src = vec![27; len];
            let data = packet(&src, &Protocol::Thermalright, false);
            assert_eq!(data.len() % 2048, 0);
            let n = u16::from_le_bytes([data[9], data[10]]) as usize;
            assert_eq!(n, len / 496 + 1);
            let mut got = vec![];
            for p in data.chunks(512).take(n) {
                let l = u16::from_le_bytes([p[6], p[7]]) as usize;
                got.extend_from_slice(&p[16..16 + l])
            }
            assert_eq!(got, src)
        }
    }
    #[test]
    fn import() {
        let mut p = Profile::builtins().remove(0);
        assert!(p.validate().is_err());
        p.pid = Some(42);
        p.validate().unwrap();
        p.height = 0;
        assert!(p.validate().is_err());
    }
}

// The center is measured in millionths of the original source. Zoom is
// relative to the largest source rectangle matching the mounted display.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Crop {
    pub x: u32,
    pub y: u32,
    pub zoom: u32,
}
impl Default for Crop {
    fn default() -> Self {
        Self {
            x: 500_000,
            y: 500_000,
            zoom: 100,
        }
    }
}
impl Crop {
    pub fn rect(self, source: (u32, u32), target: (u32, u32)) -> (u32, u32, u32, u32) {
        let (w, h) = source;
        let (a, b) = target;
        let ratio = (w as f64 / a as f64).min(h as f64 / b as f64) * 100.
            / self.zoom.clamp(100, 300) as f64;
        let axis = |n: u32, t: u32, c: u32| {
            let span = (t as f64 * ratio).round().clamp(1., n as f64) as u32;
            let left = (c as f64 * n as f64 / 1e6 - span as f64 / 2.)
                .round()
                .clamp(0., (n - span) as f64) as u32;
            (left, span)
        };
        let (x, cw) = axis(w, a, self.x);
        let (y, ch) = axis(h, b, self.y);
        (x, y, cw, ch)
    }
    pub fn constrain(&mut self, source: (u32, u32), target: (u32, u32)) {
        self.zoom = self.zoom.clamp(100, 300);
        let (_, _, w, h) = self.rect(source, target);
        let bound = |v: u32, n: u32, len: u32| {
            let pad = (500_000u64 * len as u64 / n as u64) as u32;
            v.clamp(pad, 1_000_000 - pad)
        };
        self.x = bound(self.x, source.0, w);
        self.y = bound(self.y, source.1, h);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Metric {
    pub enabled: bool,
    pub temperature: bool,
    pub usage: bool,
    pub bar: bool,
}
impl Default for Metric {
    fn default() -> Self {
        Self {
            enabled: true,
            temperature: true,
            usage: true,
            bar: true,
        }
    }
}
impl Metric {
    pub fn visible(self) -> bool {
        self.enabled && (self.temperature || self.usage || self.bar)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub cpu: Metric,
    pub gpu: Metric,
    pub accent: u32,
    pub opacity: u8,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            cpu: Metric::default(),
            gpu: Metric::default(),
            accent: 0xbe78ff,
            opacity: 73,
        }
    }
}
impl Display {
    pub fn crop(&self) -> Option<Crop> {
        if self.pattern {
            return None;
        }
        self.crops.get(self.file.as_ref()?).copied()
    }
    pub fn set_crop(&mut self, crop: Option<Crop>) {
        if let Some(p) = &self.file {
            if let Some(v) = crop {
                self.crops.insert(p.clone(), v);
            } else {
                self.crops.remove(p);
            }
        }
    }
    pub fn has_stats(&self) -> bool {
        self.stats && (self.style.cpu.visible() || self.style.gpu.visible())
    }
}

pub fn thermal_jpeg(bytes: &[u8]) -> Result<Vec<u8>> {
    ensure!(bytes.len() >= 512, "Short Thermalright packet");
    let n = u32::from_le_bytes(bytes[2..6].try_into()?) as usize;
    ensure!(n > 0 && n <= bytes.len(), "Invalid Thermalright length");
    let mut jpeg = Vec::with_capacity(n);
    for chunk in bytes.chunks_exact(512) {
        let len = u16::from_le_bytes([chunk[6], chunk[7]]) as usize;
        ensure!(
            len <= 496 && jpeg.len() + len <= n,
            "Invalid Thermalright chunk"
        );
        jpeg.extend_from_slice(&chunk[16..16 + len]);
        if jpeg.len() == n {
            return Ok(jpeg);
        }
    }
    anyhow::bail!("Incomplete Thermalright frame")
}
// The firmware reports the visible dimensions and the rotation needed to
// write an upright picture to its framebuffer. Manual overrides are relative
// to that mounting in the preview, but absolute on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mount {
    pub size: (u32, u32),
    pub auto: Option<u16>,
}
impl Mount {
    pub fn relative(self, rotation: Option<u16>) -> u16 {
        let auto = self.auto.unwrap_or(0);
        (rotation.unwrap_or(auto) + 360 - auto) % 360
    }
    pub fn canvas(self, rotation: Option<u16>) -> (u32, u32) {
        crate::media::canvas(self.size.0, self.size.1, 0, self.relative(rotation))
    }
    pub fn source_delta(self, rotation: Option<u16>, dx: f64, dy: f64) -> (f64, f64) {
        match self.relative(rotation) {
            90 => (dy, -dx),
            180 => (-dx, -dy),
            270 => (-dy, dx),
            _ => (dx, dy),
        }
    }
}
impl Display {
    pub fn offline_mount(&self) -> Mount {
        let size = if self.profile.pid.is_none() {
            (480, 480)
        } else {
            (self.profile.width, self.profile.height)
        };
        Mount { size, auto: None }
    }
    pub fn offline_size(&self) -> (u32, u32) {
        self.offline_mount().canvas(self.profile.rotation)
    }
}

#[test]
fn resolution_independent_framing_and_thermal_packets() {
    let mut crop = Crop {
        x: 0,
        y: 1_000_000,
        zoom: 200,
    };
    crop.constrain((1600, 400), (480, 480));
    assert_eq!(crop.rect((1600, 400), (480, 480)), (0, 200, 200, 200));
    assert_eq!(crop.rect((800, 200), (240, 240)), (0, 100, 100, 100));
    assert_eq!(
        Crop::default().rect((1200, 600), (1920, 480)),
        (0, 150, 1200, 300)
    );
    for len in [1, 495, 496, 497, 1984, 300000] {
        let data = (0..len).map(|v| v as u8).collect::<Vec<_>>();
        assert_eq!(
            thermal_jpeg(&packet(&data, &Protocol::Thermalright, false)).unwrap(),
            data
        );
    }
}

#[test]
fn rotation_uses_the_reported_mount_for_framing_and_panning() {
    let mount = Mount {
        size: (800, 480),
        auto: Some(270),
    };
    assert_eq!(mount.canvas(None), (800, 480));
    for (angle, relative, size, movement) in [
        (270, 0, (800, 480), (1., 2.)),
        (0, 90, (480, 800), (2., -1.)),
        (90, 180, (800, 480), (-1., -2.)),
        (180, 270, (480, 800), (-2., 1.)),
    ] {
        assert_eq!(mount.relative(Some(angle)), relative);
        assert_eq!(mount.canvas(Some(angle)), size);
        assert_eq!(mount.source_delta(Some(angle), 1., 2.), movement);
        assert_eq!(size, crate::media::canvas(800, 480, 270, angle));
    }
}
