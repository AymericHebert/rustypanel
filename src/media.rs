use crate::model::*;
use anyhow::{Context, Result, ensure};
use image::{AnimationDecoder, DynamicImage as Img, Rgb, RgbImage, imageops::FilterType};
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
pub fn fit(im: &Img, w: u32, h: u32, mode: &Fit) -> Img {
    if (im.width(), im.height()) == (w, h) {
        return im.clone();
    }
    let f = FilterType::Lanczos3;
    match mode {
        Fit::Fill => im.resize_to_fill(w, h, f),
        Fit::Stretch => im.resize_exact(w, h, f),
        Fit::Contain => {
            let mut out = Img::new_rgb8(w, h);
            let s = im.resize(w, h, f);
            image::imageops::overlay(
                &mut out,
                &s,
                ((w - s.width()) / 2) as i64,
                ((h - s.height()) / 2) as i64,
            );
            out
        }
    }
}
// Keep the wire resolution fixed. Some LCDs magnify small JPEG buffers.
pub fn render(im: &Img, w: u32, h: u32, mode: &Fit, scale: u8) -> Img {
    let pct = u32::from(scale.clamp(25, 100));
    if pct == 100 {
        return fit(im, w, h, mode);
    }
    let (sw, sh) = ((w * pct / 100).max(1), (h * pct / 100).max(1));
    let mut frame = Img::new_rgb8(w, h);
    image::imageops::overlay(
        &mut frame,
        &fit(im, sw, sh, mode),
        ((w - sw) / 2) as i64,
        ((h - sh) / 2) as i64,
    );
    frame
}
pub fn pattern(w: u32, h: u32) -> Img {
    let colors = [
        [96, 205, 255],
        [255, 163, 93],
        [255, 255, 255],
        [240, 54, 70],
        [38, 190, 98],
        [55, 90, 250],
    ];
    Img::ImageRgb8(RgbImage::from_fn(w, h, |x, y| {
        Rgb(if x < 3 || y < 3 || x + 3 >= w || y + 3 >= h {
            [255; 3]
        } else if y < h / 5 {
            [24; 3]
        } else {
            colors[(x * 6 / w) as usize]
        })
    }))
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
                    &format!("fps=20,scale={w}:{h}:force_original_aspect_ratio=decrease"),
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
pub fn encode(img: &Img, angle: u16, max: usize) -> Result<Vec<u8>> {
    let rotated = match angle {
        90 => img.rotate90(),
        180 => img.rotate180(),
        270 => img.rotate270(),
        _ => img.to_rgb8().into(),
    };
    let rgb = rotated.into_rgb8();
    for quality in [
        95, 92, 89, 86, 82, 77, 72, 66, 60, 54, 48, 42, 36, 30, 24, 18, 12, 6,
    ] {
        let mut buf = Vec::new();
        // Baseline JPEG with 16x16 MCUs, like the Windows GDI+ encoder.
        let mut encoder = jpeg_encoder::Encoder::new(&mut buf, quality);
        encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_2);
        encoder.encode(
            rgb.as_raw(),
            rgb.width().try_into()?,
            rgb.height().try_into()?,
            jpeg_encoder::ColorType::Rgb,
        )?;
        if buf.len() <= max {
            return Ok(buf);
        }
    }
    anyhow::bail!("Image exceeds LCD frame limit")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_frame_and_sampling() {
        let im = Img::ImageRgb8(RgbImage::from_pixel(480, 480, Rgb([255; 3])));
        let scaled = render(&im, 480, 480, &Fit::Contain, 75);
        let bytes = encode(&scaled, 270, 81920).unwrap();
        let start = bytes.windows(2).position(|b| b == [255, 192]).unwrap();
        assert_eq!(bytes[start + 11], 0x22);
        let frame = image::load_from_memory(&bytes).unwrap().into_rgb8();
        assert_eq!(frame.dimensions(), (480, 480));
        for x in [0, 55, 65, 240, 410, 425, 479] {
            assert_eq!(frame.get_pixel(x, 240)[0] > 128, (60..420).contains(&x));
        }
    }
    #[test]
    fn canvas_size() {
        assert_eq!(canvas(1920, 462, 180, 90), (462, 1920));
        assert_eq!(canvas(2400, 1080, 90, 270), (2400, 1080));
    }
    #[test]
    fn rotation() {
        let p = pattern(320, 160);
        let enc = encode(&p, 90, 50000).unwrap();
        let i = image::load_from_memory(&enc).unwrap();
        assert_eq!((i.width(), i.height()), (160, 320));
    }
    #[test]
    fn theme() {
        let mut t = tempfile::Builder::new().suffix(".zt").tempfile().unwrap();
        use std::io::Write;
        let mut data = vec![220, 1, 0, 0, 0, 0, 0, 0, 0];
        let jpg = encode(&pattern(128, 64), 0, 50000).unwrap();
        data.extend((jpg.len() as u32).to_le_bytes());
        data.extend(jpg);
        t.write_all(&data).unwrap();
        assert_eq!(preview(t.path()).unwrap().height(), 64);
    }
}

#[cfg(test)]
mod import_tests {
    use super::*;
    use crate::lovingcool::Info;
    use image::codecs::gif::GifEncoder;
    #[test]
    fn gif_and_png_on_auto_detected_panel() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let png = temp.path().join("écran 1.png");
        let gif = temp.path().join("écran 2.gif");
        let input = pattern(96, 96);
        input.save(&png)?;
        {
            let mut writer = GifEncoder::new(File::create(&gif)?);
            for img in [&input, &input.rotate180()] {
                writer.encode_frame(image::Frame::new(img.to_rgba8()))?;
            }
        }
        let info = Info::parse(
            &serde_json::json!({"cmd":"info","data":{"width":480,"height":480,"angle":270,"version":"3.1"}}),
        )?;
        let profile = Profile::builtins().remove(0);
        let (w, h) = info.size(&profile)?;
        for (file, count) in [(png, 1), (gif, 2)] {
            assert_eq!(preview(&file)?.width(), 96);
            let mut seen = 0;
            for f in frames(&file, w, h)? {
                let (img, _) = f?;
                let jpg = encode(&fit(&img, w, h, &Fit::Fill), info.angle, 80 * 1024)?;
                let bytes = packet(&jpg, &profile.protocol, info.version > 2.8);
                assert_eq!(bytes.len(), jpg.len() + 6);
                let decoded = image::load_from_memory(&bytes[4..bytes.len() - 2])?;
                assert_eq!((decoded.width(), decoded.height()), (480, 480));
                seen += 1;
            }
            assert_eq!(seen, count);
        }
        Ok(())
    }
}
