use crate::{cache, device::Device, imaging, media, model::*};
use anyhow::{Result, ensure};
use font8x8::UnicodeFonts;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

pub static PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub struct Worker {
    pub(crate) mount: Arc<Mutex<Option<Mount>>>,
    pub tx: Sender<Option<Display>>,
    pub states: Receiver<String>,
    pub thread: thread::JoinHandle<()>,
}
impl Worker {
    pub fn mount(&self) -> Option<Mount> {
        *self.mount.lock().unwrap()
    }
}
pub fn start(mut d: Display) -> Worker {
    let mount = Arc::new(Mutex::new(None));
    let detected = mount.clone();
    let (tx, rx) = channel();
    let (state, states) = channel();
    let thread = thread::spawn(move || {
        let mut recovery = crate::recovery::Recovery::new(&d.profile);
        let mut dev = None;
        loop {
            let mut pending = None;
            let wait = if d.enabled {
                let _ = state.send("Connecting…".into());
                let result = (|| -> Result<()> {
                    if dev.is_none() {
                        let device = Device::open(&d, &mut recovery)?;
                        *detected.lock().unwrap() = Some(Mount {
                            size: device.size,
                            auto: Some(device.angle),
                        });
                        dev = Some(device);
                    }
                    let mut next = |duration| {
                        pending = change(&rx, duration);
                        pending.is_some()
                    };
                    stream(dev.as_mut().unwrap(), &d, &state, &mut next)
                })();
                if pending.is_none()
                    && let Err(e) = result
                {
                    let _ = state.send(format!("{e:#}"));
                    dev = None;
                }
                Duration::from_secs(5)
            } else {
                dev = None;
                let _ = state.send("Turned off".into());
                Duration::from_secs(86400)
            };
            match pending.or_else(|| change(&rx, wait)) {
                Some(Some(new)) => {
                    if d.exclude != new.exclude
                        || d.profile.vid != new.profile.vid
                        || d.profile.pid != new.profile.pid
                        || d.profile.protocol != new.profile.protocol
                    {
                        drop(dev.take());
                        *detected.lock().unwrap() = None;
                        if d.profile.vid != new.profile.vid || d.profile.pid != new.profile.pid {
                            recovery.clean();
                            recovery = crate::recovery::Recovery::new(&new.profile);
                        }
                    }
                    if d.reconnect != new.reconnect {
                        drop(dev.take());
                        recovery.manual = true;
                    }
                    d = new;
                }
                Some(None) => {
                    if let Some(mut device) = dev {
                        device.shutdown()
                    }
                    if d.profile.protocol == Protocol::LovingCool {
                        recovery.clean();
                    }
                    break;
                }
                None => (),
            }
        }
    });
    Worker {
        mount,
        tx,
        states,
        thread,
    }
}

pub(crate) fn stream(
    dev: &mut Device,
    d: &Display,
    state: &Sender<String>,
    next: &mut dyn FnMut(Duration) -> bool,
) -> Result<()> {
    let kind = &d.profile.protocol;
    let lc = *kind == Protocol::LovingCool;
    let rot = d.profile.rotation.unwrap_or(dev.angle);
    let (w, h) = Mount {
        size: dev.size,
        auto: Some(dev.angle),
    }
    .canvas(d.profile.rotation);
    let canvas_size = (w, h);
    let small = w.max(h) < 1024;
    let floor = d.min_frame.unwrap_or(if lc && small { 100 } else { 0 });
    let percent = d
        .anim_percent
        .unwrap_or(if lc && !small { 50 } else { 100 });
    let _ = state.send(format!("{w} × {h}    Preparing wallpaper…"));
    let mut key = DefaultHasher::new();
    (
        2,
        &d.profile.name,
        w,
        h,
        rot,
        dev.limit,
        dev.modern,
        percent,
        &d.file,
    )
        .hash(&mut key);
    if let Some(crop) = d.crop() {
        ("crop-v1", crop).hash(&mut key);
    } else if d.contain || d.scale != 100 || d.pattern {
        (d.contain, d.scale, d.pattern).hash(&mut key);
    }
    if let Some(path) = &d.file
        && !d.pattern
    {
        let m = path.metadata()?;
        (m.len(), m.modified()?).hash(&mut key);
    }
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let path = root.join(format!("RustyPanel/frames/{:016x}.lcw", key.finish()));
    let mut frames = cache::prepare(&path, |put| {
        let src: media::Frames = if d.pattern {
            let colors = [
                [255, 255, 255],
                [255, 255, 0],
                [0, 255, 255],
                [0, 255, 0],
                [255, 0, 255],
                [255, 0, 0],
                [0, 0, 255],
                [0, 0, 0],
            ];
            let im =
                image::RgbImage::from_fn(w, h, |x, _| image::Rgb(colors[(x * 8 / w) as usize]));
            Box::new(std::iter::once(Ok((im.into(), 0))))
        } else if let Some(p) = &d.file {
            if d.crop().is_some() {
                media::source(p, 0)?
            } else {
                media::frames_fit(p, w, h, d.contain)?
            }
        } else {
            let mut img = image::RgbImage::from_pixel(w, h, image::Rgb([21, 25, 35]));
            label(&mut img, "RustyPanel", true, 120);
            label(&mut img, "Choose a wallpaper", false, 100);
            Box::new(std::iter::once(Ok((img.into(), 0))))
        };
        let mut src = src.take(1800).peekable();
        let mut quality = 92;
        let mut count = 0;
        while let Some(frame) = src.next() {
            ensure!(!next(Duration::ZERO), "Selection changed");
            let (img, delay) = frame?;
            let anim = count != 0 || src.peek().is_some();
            let scale = |n: u32| {
                if anim && percent != 100 {
                    ((n * percent + 100) / 200).max(1) * 2
                } else {
                    n
                }
            };
            let limit = if !lc && anim { 300000 } else { dev.limit };
            let (w, h) = (scale(w), scale(h));
            let img = if d.crop().is_some() || ((d.contain || d.scale != 100) && !d.pattern) {
                media::compose(&img, d, w, h)
            } else {
                img
            };
            let jpeg = imaging::render(&img, w, h, rot, limit, &mut quality)?;
            put(delay, &packet(&jpeg, kind, dev.modern))?;
            count += 1;
            if count % 10 == 0 {
                let _ = state.send(format!(
                    "{} × {}    Preparing frame {count}…",
                    canvas_size.0, canvas_size.1
                ));
            }
        }
        Ok(())
    })?;
    let count = frames.len();
    let mut i = 0;
    let port = dev
        .port()
        .map(|name| format!("    {name}"))
        .unwrap_or_default();
    let mut monitor = d
        .has_stats()
        .then(|| crate::sensors::Monitor::start(d.argus_path.clone()));
    while !next(Duration::ZERO) {
        let now = Instant::now();
        let delay = frames.read(i)? as u64;
        if let Some(cpu) = &mut monitor {
            let bytes = &frames.buf;
            let unpacked;
            let jpeg = if !lc {
                unpacked = thermal_jpeg(bytes)?;
                &unpacked[..]
            } else if dev.modern {
                ensure!(bytes.len() > 6, "Invalid header");
                &bytes[4..bytes.len() - 2]
            } else {
                bytes
            };
            let img = image::load_from_memory(jpeg)?;
            let visible = match rot {
                90 => img.rotate270(),
                180 => img.rotate180(),
                270 => img.rotate90(),
                _ => img,
            }
            .into_rgb8();

            let (w, h) = visible.dimensions();
            let out = imaging::render_stats(
                &visible.into(),
                w,
                h,
                rot,
                if !lc && count > 1 { 300000 } else { dev.limit },
                &mut 90,
                Some((cpu.sample(), d.size, d.top, d.style)),
            )?;
            dev.send(&packet(&out, kind, dev.modern))?
        } else {
            dev.send(&frames.buf)?
        }
        if i == 0 {
            let detail = if count == 1 {
                "Still image".to_owned()
            } else {
                format!("{count} frames")
            };
            let _ = state.send(format!("{w} × {h}    {rot}°{port}    {detail}"));
        }
        let paused = PAUSED.load(std::sync::atomic::Ordering::Relaxed);
        if !paused {
            i = (i + 1) % count;
        }
        let ms = if paused {
            1000
        } else if count == 1 {
            d.interval
        } else {
            delay.max(floor).max(15)
        };
        if next(Duration::from_millis(ms).saturating_sub(now.elapsed())) {
            break;
        }
    }
    Ok(())
}

// Timeout means keep playing. A queued None or a closed channel stops the
// writer. Coalesce fast selections so a slider drag does not enqueue renders.
fn change(rx: &Receiver<Option<Display>>, wait: Duration) -> Option<Option<Display>> {
    use std::sync::mpsc::RecvTimeoutError;
    let mut next = match rx.recv_timeout(wait) {
        Ok(v) => v,
        Err(RecvTimeoutError::Timeout) => return None,
        Err(RecvTimeoutError::Disconnected) => return Some(None),
    };
    while next.is_some() {
        match rx.try_recv() {
            Ok(v) => next = v,
            Err(std::sync::mpsc::TryRecvError::Empty) => break,
            Err(_) => return Some(None),
        }
    }
    Some(next)
}
#[cfg(test)]
#[test]
fn latest_selection_and_shutdown() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut d = Display::from(Profile::builtins().remove(0));
    for name in ["one.gif", "two.png", "three.gif"] {
        d.file = Some(name.into());
        tx.send(Some(d.clone())).unwrap();
    }
    assert_eq!(change(&rx, Duration::ZERO), Some(Some(d.clone())));
    assert_eq!(change(&rx, Duration::ZERO), None);
    tx.send(Some(d)).unwrap();
    tx.send(None).unwrap();
    assert_eq!(change(&rx, Duration::from_secs(5)), Some(None));
}
fn label(im: &mut image::RgbImage, text: &str, top: bool, size: u32) {
    let s = (im.height() * size / 8000)
        .max(1)
        .min((im.width() / (8 * text.len() as u32)).max(1));
    let y = if top {
        0
    } else {
        im.height().saturating_sub(12 * s)
    };
    let offset = im.width().saturating_sub(8 * s * text.len() as u32) / 2;
    for (i, c) in text.chars().enumerate() {
        if let Some(bits) = font8x8::BASIC_FONTS.get(c) {
            for dy in 0..12 * s {
                for dx in 0..8 * s {
                    let x = offset + i as u32 * 8 * s + dx;
                    if x >= im.width() || y + dy >= im.height() {
                        continue;
                    }
                    let on = (2..10).contains(&(dy / s))
                        && bits[(dy / s - 2) as usize] & (1 << (dx / s)) != 0;
                    im.put_pixel(
                        x,
                        y + dy,
                        image::Rgb(if on { [96, 205, 255] } else { [24; 3] }),
                    );
                }
            }
        }
    }
}
