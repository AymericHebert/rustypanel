use crate::model::*;
use anyhow::{Result, ensure};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub const NAMES: [&str; 2] = ["LOVINGCOOL", "Thermalright"];
pub const KEYS: [&str; 2] = ["lovingcool", "thermalright"];
pub struct Config {
    pub base: PathBuf,
    pub panels: Vec<Display>,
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
        for (i, p) in Profile::builtins().into_iter().enumerate() {
            let key = KEYS[i];
            let get = |k: &str| {
                values
                    .get(&format!("{key}.{k}"))
                    .map(String::as_str)
                    .unwrap_or("")
            };
            let profile_file = base.join(format!("{key}.json"));
            let mut d = Display::from(if profile_file.exists() {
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
            d.stats = i == 0 && get("stats") == "1";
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
        Ok(Self {
            base,
            panels,
            values,
        })
    }
    pub fn save(&mut self) -> Result<()> {
        for (i, d) in self.panels.iter().enumerate() {
            let mut set = |k: &str, v: String| {
                self.values.insert(format!("{}.{}", KEYS[i], k), v);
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
            if i == 0 {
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
