use anyhow::{Context, Result, ensure};
use image::{AnimationDecoder, DynamicImage as Img};
use std::{
    fs::File,
    io::{BufReader, Read},
    path::Path,
    process::{Child, Command, Stdio},
};
// The native framebuffer shape must stay fixed when a user overrides rotation.
pub fn canvas(w: u32, h: u32, auto: u16, angle: u16) -> (u32, u32) {
    if auto % 180 != angle % 180 {
        (h, w)
    } else {
        (w, h)
    }
}
struct Video(Child);
impl Drop for Video {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn number(r: &mut impl Read) -> Result<u32> {
    let mut b = [0; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}
pub type Frames = Box<dyn Iterator<Item = Result<(Img, u32)>>>;
pub fn frames_fit(path: &Path, w: u32, h: u32, contain: bool) -> Result<Frames> {
    decode(path, Some((w, h, contain)), 0)
}
fn ffmpeg() -> Result<Command> {
    let bin = std::env::current_exe()?.with_file_name("ffmpeg.exe");
    let mut c = Command::new(if bin.exists() { bin } else { "ffmpeg".into() });
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x08000000);
    }
    c.args(["-nostdin", "-protocol_whitelist", "file,pipe"]);
    Ok(c)
}
pub fn source(path: &Path, frame: usize) -> Result<Frames> {
    decode(path, None, frame)
}
fn decode(path: &Path, layout: Option<(u32, u32, bool)>, frame: usize) -> Result<Frames> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let mut f = BufReader::new(File::open(path)?);
    match ext.as_str() {
        "gif" => {
            let iter = image::codecs::gif::GifDecoder::new(f)?.into_frames();
            Ok(Box::new(iter.map(|a| {
                let frame = a?;
                let (n, d) = frame.delay().numer_denom_ms();
                let ms = n / d;
                Ok((
                    Img::ImageRgba8(frame.into_buffer()),
                    if ms < 20 { 100 } else { ms },
                ))
            })))
        }
        "zt" => {
            let mut tag = [0];
            f.read_exact(&mut tag)?;
            let count = number(&mut f)?;
            ensure!(
                tag == [220] && (1..=100000).contains(&count),
                "Invalid TRCC theme"
            );
            let ts = (0..count)
                .map(|_| number(&mut f))
                .collect::<Result<Vec<_>>>()?;
            Ok(Box::new((0..ts.len()).map(move |i| {
                let len = number(&mut f)?;
                ensure!(len <= 32 * 1024 * 1024, "Oversize theme frame");
                let mut data = vec![0; len as usize];
                f.read_exact(&mut data)?;
                let a = i.min(ts.len().saturating_sub(2));
                let delay = ts
                    .get(a + 1)
                    .map_or(0, |v| v.saturating_sub(ts[a]).clamp(20, 5000));
                Ok((image::load_from_memory(&data)?, delay))
            })))
        }
        "mp4" | "mkv" | "webm" | "mov" | "wmv" | "avi" | "heic" | "avif" => {
            let mut c = ffmpeg()?;
            if frame > 0 {
                c.args(["-ss", &format!("{:.3}", frame as f64 / 20.)]);
            }
            let filter = match layout {
                Some((w, h, true)) => {
                    format!("fps=20,scale={w}:{h}:force_original_aspect_ratio=decrease")
                }
                Some((w, h, false)) => format!(
                    "fps=20,scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}"
                ),
                None => "fps=20".into(),
            };
            let mut v = Video(
                c.args(["-v", "error", "-i"])
                    .arg(path)
                    .args([
                        "-t",
                        "90",
                        "-vf",
                        &filter,
                        "-threads",
                        "2",
                        "-compression_level",
                        "1",
                        "-f",
                        "image2pipe",
                        "-vcodec",
                        "png",
                        "-",
                    ])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .context("Install FFmpeg for video playback")?,
            );
            let mut stdout = BufReader::new(v.0.stdout.take().unwrap());
            Ok(Box::new(std::iter::from_fn(move || {
                let _keep = &v;
                let mut png = vec![0; 8];
                if stdout.read_exact(&mut png).is_err() {
                    return None;
                }
                Some((|| -> Result<_> {
                    loop {
                        let mut head = [0; 8];
                        stdout.read_exact(&mut head)?;
                        let len = u32::from_be_bytes(head[..4].try_into()?) as usize;
                        ensure!(
                            len + png.len() < 96 * 1024 * 1024,
                            "Video frame is too large"
                        );
                        png.extend(head);
                        let i = png.len();
                        png.resize(i + len + 4, 0);
                        stdout.read_exact(&mut png[i..])?;
                        if &head[4..] == b"IEND" {
                            break;
                        }
                    }
                    Ok((image::load_from_memory(&png)?, 50))
                })())
            })))
        }
        _ => {
            let img = image::open(path)?;
            Ok(Box::new(std::iter::once(Ok((img, 0)))))
        }
    }
}
pub fn preview(path: &Path) -> Result<Img> {
    let im = frames_fit(path, 720, 480, true)?
        .next()
        .context("Empty media")??
        .0;
    Ok(if im.width() > 720 || im.height() > 480 {
        im.thumbnail(720, 480)
    } else {
        im
    })
}

pub fn compose(img: &Img, d: &crate::model::Display, w: u32, h: u32) -> Img {
    if let Some(crop) = d.crop() {
        let (x, y, cw, ch) = crop.rect((img.width(), img.height()), (w, h));
        img.crop_imm(x, y, cw, ch)
    } else if (d.contain || d.scale != 100) && !d.pattern {
        let (tw, th) = ((w * d.scale / 100).max(1), (h * d.scale / 100).max(1));
        let filter = image::imageops::FilterType::Lanczos3;
        let resized = if d.contain {
            img.resize(tw, th, filter)
        } else {
            img.resize_to_fill(tw, th, filter)
        };
        let mut canvas = image::DynamicImage::new_rgb8(w, h);
        image::imageops::overlay(
            &mut canvas,
            &resized,
            ((w - resized.width()) / 2) as i64,
            ((h - resized.height()) / 2) as i64,
        );
        canvas
    } else {
        img.clone()
    }
}

// Index only timestamps. Pixel data is decoded on demand by the editor worker.
pub struct Timeline {
    pub times: Vec<u64>,
    pub video: bool,
}
impl Timeline {
    pub fn open(path: &Path, stop: &std::sync::atomic::AtomicBool) -> Result<Self> {
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let mut times = vec![0];
        let mut video = false;
        match ext.as_str() {
            "gif" => {
                let mut opts = gif::DecodeOptions::new();
                opts.skip_frame_decoding(true);
                let mut gif = opts.read_info(BufReader::new(File::open(path)?))?;
                while times.len() <= 1800 && !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    let Some(frame) = gif.read_next_frame()? else {
                        break;
                    };
                    let ms = frame.delay as u64 * 10;
                    times.push(times.last().unwrap() + if ms < 20 { 100 } else { ms });
                }
            }
            "zt" => {
                let mut f = BufReader::new(File::open(path)?);
                let mut tag = [0];
                f.read_exact(&mut tag)?;
                let count = number(&mut f)?.min(1800);
                let mut prev = number(&mut f)?;
                let mut delay = 0;
                for _ in 1..count {
                    let next = number(&mut f)?;
                    delay = next.saturating_sub(prev).clamp(20, 5000) as u64;
                    times.push(times.last().unwrap() + delay);
                    prev = next;
                }
                times.push(times.last().unwrap() + delay);
            }
            "mp4" | "mkv" | "webm" | "mov" | "wmv" | "avi" => {
                video = true;
                let out = ffmpeg()?
                    .args(["-hide_banner", "-i"])
                    .arg(path)
                    .output()
                    .context("Install FFmpeg for video preview")?;
                let info = String::from_utf8_lossy(&out.stderr);
                let seconds = info
                    .lines()
                    .find_map(|line| {
                        let mut t = line
                            .trim()
                            .strip_prefix("Duration: ")?
                            .split(',')
                            .next()?
                            .split(':');
                        Some(
                            t.next()?.parse::<f64>().ok()? * 3600.
                                + t.next()?.parse::<f64>().ok()? * 60.
                                + t.next()?.parse::<f64>().ok()?,
                        )
                    })
                    .unwrap_or(90.);
                let frames = (seconds * 20.).round().clamp(1., 1800.) as u64;
                times = (0..=frames).map(|i| i * 50).collect();
            }
            _ => times.push(0),
        }
        ensure!(times.len() >= 2, "No frames");
        Ok(Self { times, video })
    }
    pub fn len(&self) -> usize {
        self.times.len() - 1
    }
    pub fn index(&self, time: u64) -> usize {
        self.times
            .partition_point(|&t| t <= time)
            .saturating_sub(1)
            .min(self.len() - 1)
    }
}
