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
pub fn frames(path: &Path, w: u32, h: u32) -> Result<Frames> {
    frames_fit(path, w, h, false)
}
pub fn frames_fit(path: &Path, w: u32, h: u32, contain: bool) -> Result<Frames> {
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
            let bin = std::env::current_exe()?.with_file_name("ffmpeg.exe");
            let mut c = Command::new(if bin.exists() { bin } else { "ffmpeg".into() });
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x08000000);
            }
            let mut v = Video(
                c.args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-protocol_whitelist",
                    "file,pipe",
                    "-i",
                ])
                .arg(path)
                .args([
                    "-t",
                    "90",
                    "-vf",
                    &if contain {
                        format!("fps=20,scale={w}:{h}:force_original_aspect_ratio=decrease")
                    } else {
                        format!(
                            "fps=20,scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}"
                        )
                    },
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
    let im = frames(path, 720, 480)?.next().context("Empty media")??.0;
    Ok(if im.width() > 720 || im.height() > 480 {
        im.thumbnail(720, 480)
    } else {
        im
    })
}
