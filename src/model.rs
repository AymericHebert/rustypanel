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
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Fit {
    #[default]
    Fill,
    Contain,
    Stretch,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Display {
    pub profile: Profile,
    pub file: Option<PathBuf>,
    pub fit: Fit,
    pub enabled: bool,
    pub stats: bool,
}
impl From<Profile> for Display {
    fn from(profile: Profile) -> Self {
        Self {
            profile,
            file: None,
            fit: Fit::Fill,
            enabled: true,
            stats: false,
        }
    }
}
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Settings {
    pub panels: Vec<Display>,
    pub files: Vec<PathBuf>,
    pub theme: String,
    pub tray: bool,
    pub startup: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            panels: Profile::builtins().into_iter().map(Into::into).collect(),
            files: vec![],
            theme: "System".into(),
            tray: true,
            startup: false,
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
