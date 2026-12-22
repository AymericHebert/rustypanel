use crate::model::*;
use anyhow::{Result, ensure};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const KEYS: [&str; 2] = ["lovingcool", "thermalright"];
#[derive(Clone)]
pub struct Config {
    pub base: PathBuf,
    pub panels: Vec<Display>,
    pub recent: Vec<PathBuf>,
    pub values: BTreeMap<String, String>,
}
impl Config {
    pub fn read(base: PathBuf) -> Result<Self> {
        fs::create_dir_all(base.join("Wallpapers"))?;
        let path = base.join("RustyPanel.ini");
        let src = if path.exists() {
            path
        } else {
            base.join("LcdWall.ini")
        };
        let mut values = BTreeMap::new();
        if src.exists() {
            let text = fs::read_to_string(src)?;
            for line in text.trim_start_matches('\u{feff}').lines() {
                if let Some((k, v)) = line.split_once('=')
                    && !k.trim().starts_with(';')
                {
                    values.insert(k.trim().to_lowercase(), v.trim().to_owned());
                }
            }
        }
        let mut panels = vec![];
        let custom: Vec<Profile> = values
            .get("models")
            .map(|s| serde_json::from_str(s))
            .transpose()?
            .unwrap_or_default();
        let mut profiles = Profile::builtins();
        for profile in custom {
            profile.validate()?;
            profiles.push(profile);
        }
        for (i, p) in profiles.into_iter().enumerate() {
            let key = panel_key(i, &p);
            let get = |k: &str| {
                values
                    .get(&format!("{key}.{k}"))
                    .map(String::as_str)
                    .unwrap_or("")
            };
            let profile_file = base.join(format!("{key}.json"));
            let mut d = Display::from(if i < 2 && profile_file.exists() {
                let custom: Profile = serde_json::from_slice(&fs::read(profile_file)?)?;
                custom.validate()?;
                ensure!(
                    custom.protocol == p.protocol,
                    "Incorrect protocol for {key}"
                );
                custom
            } else {
                p
            });
            d.argus_path = values
                .get("stats.argus_path")
                .filter(|p| !p.is_empty())
                .map(|p| base.join(p));
            d.enabled = get("enabled") != "0";
            if !get("image").is_empty() {
                d.file = Some(base.join(get("image")))
            }
            if !get("rotate").is_empty() {
                d.profile.rotation = get("rotate")
                    .parse()
                    .ok()
                    .filter(|n| matches!(n, 0 | 90 | 180 | 270));
            }
            d.scale = get("scale").parse::<u32>().unwrap_or(100).clamp(25, 100);
            d.contain = get("fit") == "contain";
            d.stats = get("stats") == "1";
            d.style = serde_json::from_str(get("stats_style")).unwrap_or_default();
            d.style.accent &= 0xffffff;
            d.style.opacity = d.style.opacity.min(100);
            let crops: BTreeMap<PathBuf, Crop> =
                serde_json::from_str(get("crops")).unwrap_or_default();
            d.crops = crops
                .into_iter()
                .map(|(path, mut crop)| {
                    crop.zoom = crop.zoom.clamp(100, 300);
                    (base.join(path), crop)
                })
                .collect();
            d.top = get("stats_position").eq_ignore_ascii_case("top");
            d.size = get("stats_size")
                .parse::<u32>()
                .unwrap_or(80)
                .clamp(40, 200);
            d.interval = get("interval_ms")
                .parse::<u64>()
                .unwrap_or(1000)
                .clamp(100, if i == 0 { 1000 } else { 60000 });
            d.min_frame = get("min_frame_ms")
                .parse::<u64>()
                .ok()
                .map(|v| v.min(60000));
            d.anim_percent = get("anim_scale")
                .parse::<f32>()
                .ok()
                .filter(|x| *x > 0.1 && *x <= 1.)
                .map(|x| (x * 100.).round() as u32);
            if !get("port").is_empty() {
                d.port = Some(get("port").into())
            }
            panels.push(d)
        }
        let recent: Vec<PathBuf> = values
            .get("recent")
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        let recent = recent
            .into_iter()
            .map(|p| base.join(p))
            .filter(|p| p.is_file())
            .collect();
        Self::exclusions(&mut panels);
        Ok(Self {
            recent,
            base,
            panels,
            values,
        })
    }
    pub fn exclusions(panels: &mut [Display]) {
        let ids: Vec<_> = panels
            .iter()
            .filter_map(|d| Some((d.profile.vid, d.profile.pid?)))
            .collect();
        for panel in panels {
            if panel.profile.pid.is_none() {
                panel.exclude = ids.clone()
            }
        }
    }
    pub fn save(&mut self) -> Result<()> {
        self.values.insert(
            "models".into(),
            serde_json::to_string(
                &self
                    .panels
                    .iter()
                    .skip(2)
                    .map(|d| &d.profile)
                    .collect::<Vec<_>>(),
            )?,
        );
        self.values.insert(
            "recent".into(),
            serde_json::to_string(
                &self
                    .recent
                    .iter()
                    .map(|p| p.strip_prefix(&self.base).unwrap_or(p))
                    .collect::<Vec<_>>(),
            )?,
        );
        for (i, d) in self.panels.iter().enumerate() {
            let mut set = |k: &str, v: String| {
                self.values
                    .insert(format!("{}.{}", panel_key(i, &d.profile), k), v);
            };
            set(
                "image",
                d.file
                    .as_ref()
                    .map(|p| {
                        p.strip_prefix(&self.base)
                            .unwrap_or(p)
                            .to_string_lossy()
                            .into_owned()
                    })
                    .unwrap_or_default(),
            );
            set("enabled", (d.enabled as u8).to_string());
            set(
                "rotate",
                d.profile
                    .rotation
                    .map(|x| x.to_string())
                    .unwrap_or("-1".into()),
            );
            set("scale", d.scale.to_string());
            set("fit", if d.contain { "contain" } else { "fill" }.into());
            let crops: BTreeMap<_, _> = d
                .crops
                .iter()
                .map(|(path, crop)| (path.strip_prefix(&self.base).unwrap_or(path), crop))
                .collect();
            set("crops", serde_json::to_string(&crops)?);
            set("stats_style", serde_json::to_string(&d.style)?);
            {
                set("stats", (d.stats as u8).to_string());
                set(
                    "stats_position",
                    if d.top { "top" } else { "bottom" }.into(),
                );
                set("stats_size", d.size.to_string());
            }
        }
        let mut f = tempfile::NamedTempFile::new_in(&self.base)?;
        writeln!(f, "; RustyPanel portable settings")?;
        for (k, v) in &self.values {
            writeln!(f, "{k}={v}")?
        }
        f.persist(self.base.join("RustyPanel.ini"))?;
        Ok(())
    }
    pub fn library(&self) -> PathBuf {
        self.base.join("Wallpapers")
    }
}
pub fn files(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect()
}
pub fn supported(p: &Path) -> bool {
    matches!(
        p.extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase()
            .as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "bmp"
            | "tif"
            | "tiff"
            | "ico"
            | "webp"
            | "avif"
            | "heic"
            | "zt"
            | "mov"
            | "mp4"
            | "mkv"
            | "avi"
            | "wmv"
            | "webm"
    )
}
pub fn library(dir: &Path) -> Vec<PathBuf> {
    let mut v = files(dir);
    v.retain(|p| supported(p) && p.is_file());
    v.sort_by_cached_key(|p| p.to_string_lossy().to_lowercase());
    v
}
pub fn import(dir: &Path, p: &Path, name: Option<&str>) -> Result<PathBuf> {
    ensure!(supported(p) && p.is_file(), "Unsupported wallpaper");
    if p.parent() == Some(dir) {
        return Ok(p.into());
    }
    let stem = name
        .map(String::from)
        .unwrap_or_else(|| p.file_stem().unwrap().to_string_lossy().into_owned())
        .replace(['/', '\\', ':', '?', '*', '"', '<', '>', '|'], "_");
    let ext = p.extension().unwrap().to_string_lossy();
    let mut n = 1;
    loop {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let dest = dir.join(format!("{stem}{suffix}.{ext}"));
        if !dest.exists() {
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            std::io::copy(&mut fs::File::open(p)?, &mut tmp)?;
            tmp.persist_noclobber(&dest)?;
            return Ok(dest);
        }
        if dest.metadata()?.len() == p.metadata()?.len() && same_file(&dest, p)? {
            return Ok(dest);
        }
        n += 1;
    }
}
fn same_file(a: &Path, b: &Path) -> Result<bool> {
    use std::io::Read;
    let (mut a, mut b) = (fs::File::open(a)?, fs::File::open(b)?);
    let (mut x, mut y) = ([0; 16384], [0; 16384]);
    loop {
        let n = a.read(&mut x)?;
        if n == 0 {
            return Ok(true);
        }
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}
pub fn vendors(dir: &Path) {
    for name in ["LOVINGCOOL_MONITOR", "LOVINGCOOL_Display"] {
        let Some(app) = std::env::var_os("APPDATA") else {
            continue;
        };
        let root = PathBuf::from(app).join(name);
        let Ok(media) = root.join("media").canonicalize() else {
            continue;
        };
        let mut seen = std::collections::HashSet::new();
        for f in files(&root.join("themes")) {
            if let Ok(data) = fs::read(&f)
                && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&data)
                && let Some(path) = v["bgMedia"][0].as_str()
                && let Ok(src) = root.join(path).canonicalize()
                && src.starts_with(&media)
                && seen.insert(src.clone())
            {
                let title = v["label"].as_str().unwrap_or("Theme");
                let _ = import(dir, &src, Some(&format!("LOVINGCOOL - {title}")));
            }
        }
        for sub in ["image", "video"] {
            for f in files(&media.join(sub)) {
                if f.file_name().unwrap().to_string_lossy().starts_with("ht_") && !seen.contains(&f)
                {
                    let _ = import(dir, &f, None);
                }
            }
        }
    }
    let root = Path::new(r"C:\TRCCCAP\Data\USBLCD");
    for f in files(root) {
        if f.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("Theme")
        {
            for t in files(&f) {
                let _ = import(
                    dir,
                    &t.join("Theme.zt"),
                    Some(&format!(
                        "Thermalright - {}",
                        t.file_name().unwrap().to_string_lossy()
                    )),
                );
            }
        }
    }
    for f in files(&root.join("Web")) {
        for t in files(&f) {
            let _ = import(dir, &t, None);
        }
    }
}
#[test]
fn portable_import() {
    let temp = tempfile::tempdir().unwrap();
    let b = temp.path();
    fs::write(
        b.join("LcdWall.ini"),
        "lovingcool.rotate=270\nlovingcool.stats=1\n",
    )
    .unwrap();
    let mut c = Config::read(b.into()).unwrap();
    assert_eq!(c.panels[0].profile.rotation, Some(270));
    let src = b.join("sample.gif");
    fs::write(&src, [1, 2, 3]).unwrap();
    let copy = import(&c.library(), &src, None).unwrap();
    c.panels[0].file = Some(copy);
    c.save().unwrap();
    fs::remove_file(src).unwrap();
    let c = Config::read(b.into()).unwrap();
    assert!(c.panels[0].file.as_ref().unwrap().is_file());
    assert!(c.panels[0].stats);
}

fn panel_key(i: usize, p: &Profile) -> String {
    KEYS.get(i)
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("usb_{:04x}_{:04x}", p.vid, p.pid.unwrap_or(0)))
}

#[test]
fn extra_model_survives_restart_and_removal_of_neighbor() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = Config::read(dir.path().into()).unwrap();
    for id in [42, 43] {
        let mut d = cfg.panels[0].clone();
        d.profile.pid = Some(id);
        d.profile.name = format!("LCD {id}");
        d.scale = id as u32;
        d.contain = true;
        cfg.panels.push(d);
    }
    cfg.save().unwrap();
    let mut cfg = Config::read(dir.path().into()).unwrap();
    assert_eq!(cfg.panels[0].exclude.len(), 3);
    cfg.panels.remove(2);
    cfg.save().unwrap();
    let cfg = Config::read(dir.path().into()).unwrap();
    assert_eq!(cfg.panels[2].scale, 43);
    assert!(cfg.panels[2].contain);
    assert!(!cfg.panels[0].contain);
}

#[test]
fn migrate_then_keep_crops_and_overlay_by_panel_and_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("Wallpapers/scene.gif");
    fs::write(root.join("RustyPanel.ini"),"lovingcool.image=Wallpapers/scene.gif\nlovingcool.stats=1\nlovingcool.stats_size=80\nlovingcool.fit=contain\nlovingcool.scale=65\nlovingcool.port=COM7\n").unwrap();
    let mut config = Config::read(root.into()).unwrap();
    let first = &mut config.panels[0];
    assert_eq!(first.style, Style::default());
    assert_eq!(first.crop(), None);
    assert!(first.stats && first.contain && first.size == 80 && first.scale == 65);
    let square = Crop {
        x: 125000,
        y: 500000,
        zoom: 150,
    };
    first.set_crop(Some(square));
    first.style.cpu.usage = false;
    first.style.gpu.enabled = false;
    first.style.accent = 0x77ffee;
    first.style.opacity = 22;
    first.file = Some(root.join("other.jpg"));
    assert!(first.crop().is_none());
    let second = &mut config.panels[1];
    second.file = Some(path.clone());
    second.set_crop(Some(Crop::default()));
    config.save().unwrap();
    let mut loaded = Config::read(root.into()).unwrap();
    assert_eq!(config.panels, loaded.panels);
    let d = &mut loaded.panels[0];
    d.file = Some(path);
    assert_eq!(d.crop(), Some(square));
    assert_eq!(d.port.as_deref(), Some("COM7"));
    d.set_crop(None);
    assert!(d.contain && d.scale == 65);
    loaded.save().unwrap();
    let loaded = Config::read(root.into()).unwrap();
    assert_eq!(loaded.panels[0].crop(), None);
    assert_eq!(loaded.panels[1].crop(), Some(Crop::default()));
    assert_eq!(loaded.panels[1].style, Style::default());
}
