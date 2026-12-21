use crate::{cache, device::Device, imaging, media, model::*};
use anyhow::{Result, ensure};
use font8x8::UnicodeFonts;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
    time::{Duration, Instant},
};

pub struct Worker {
    pub tx: Sender<Option<Display>>,
    pub states: Receiver<String>,
    pub thread: thread::JoinHandle<()>,
}
pub fn start(mut d: Display) -> Worker {
    let (tx, rx) = channel();
    let (state, states) = channel();
    let thread = thread::spawn(move || {
        let mut dev = None;
        loop {
            let mut pending = None;
            let wait = if d.enabled {
                let _ = state.send("Connecting…".into());
                let result = (|| -> Result<()> {
                    if dev.is_none() {
                        dev = Some(Device::open(&d)?)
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
                    let _ = state.send(format!("{e}"));
                    dev = None;
                }
                Duration::from_secs(5)
            } else {
                dev = None;
                let _ = state.send("Turned off".into());
                Duration::from_secs(86400)
            };
            match pending.or_else(|| change(&rx, wait)) {
                Some(Some(new)) => d = new,
                Some(None) => {
                    if let Some(mut device) = dev {
                        device.shutdown()
                    }
                    break;
                }
                None => (),
            }
        }
    });
    Worker { tx, states, thread }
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
    let (w, h) = media::canvas(dev.size.0, dev.size.1, dev.angle, rot);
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
    if let Some(path) = &d.file {
        let m = path.metadata()?;
        (m.len(), m.modified()?).hash(&mut key);
    }
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let path = root.join(format!("RustyPanel/frames/{:016x}.lcw", key.finish()));
    let mut frames = cache::prepare(&path, |put| {
        let src: media::Frames = if let Some(p) = &d.file {
            media::frames(p, w, h)?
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
            let jpeg = imaging::render(&img, scale(w), scale(h), rot, limit, &mut quality)?;
            put(delay, &packet(&jpeg, kind, dev.modern))?;
            count += 1;
            if count % 10 == 0 {
                let _ = state.send(format!("{w} × {h}    Preparing frame {count}…"));
            }
        }
        Ok(())
    })?;
    let count = frames.len();
    let mut i = 0;
    let mut cpu = Cpu::default();
    while !next(Duration::ZERO) {
        let now = Instant::now();
        let delay = frames.read(i)? as u64;
        if d.stats && lc {
            let bytes = &frames.buf;
            let jpeg = if dev.modern {
                ensure!(bytes.len() > 6, "Invalid header");
                &bytes[4..bytes.len() - 2]
            } else {
                bytes
            };
            let img = image::load_from_memory(jpeg)?;
            let mut visible = match rot {
                90 => img.rotate270(),
                180 => img.rotate180(),
                270 => img.rotate90(),
                _ => img,
            }
            .into_rgb8();
            cpu.draw(&mut visible, d);
            let (w, h) = visible.dimensions();
            let out = imaging::render(&visible.into(), w, h, rot, dev.limit, &mut 92)?;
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
            let _ = state.send(format!("{w} × {h}    {rot}°    {detail}"));
        }
        i = (i + 1) % count;
        let ms = if count == 1 {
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
#[derive(Default)]
struct Cpu {
    last: Option<(u64, u64, Instant)>,
    label: String,
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
}
impl Cpu {
    fn draw(&mut self, im: &mut image::RgbImage, d: &Display) {
        if self
            .last
            .is_none_or(|(_, _, at)| at.elapsed().as_secs() >= 1)
        {
            let (mut a, mut b, mut c) = (0, 0, 0);
            if unsafe { GetSystemTimes(&mut a, &mut b, &mut c) } != 0 {
                if let Some((idle, total, _)) = self.last {
                    let dt = (b + c).saturating_sub(total).max(1);
                    self.label = format!("CPU {}%", 100 - 100 * a.saturating_sub(idle).min(dt) / dt)
                } else {
                    self.label = "CPU ...".into()
                }
                if let Some(s) = gpu() {
                    self.label.push_str(&s)
                }
                self.last = Some((a, b + c, Instant::now()))
            }
        }
        label(im, &self.label, d.top, d.size)
    }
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

fn gpu() -> Option<String> {
    use windows_sys::Win32::System::LibraryLoader::*;
    type Init = unsafe extern "C" fn() -> i32;
    type Get = unsafe extern "C" fn(u32, *mut usize) -> i32;
    type Load = unsafe extern "C" fn(usize, *mut [u32; 2]) -> i32;
    type Temp = unsafe extern "C" fn(usize, u32, *mut u32) -> i32;
    static API: std::sync::OnceLock<Option<(usize, Load, Temp)>> = std::sync::OnceLock::new();
    unsafe {
        let (handle, load, temp) = (*API.get_or_init(|| {
            let lib = LoadLibraryExW(
                windows_sys::core::w!("nvml.dll"),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if lib.is_null() {
                return None;
            }
            let init: Init =
                std::mem::transmute(GetProcAddress(lib, c"nvmlInit_v2".as_ptr().cast())?);
            let get: Get = std::mem::transmute(GetProcAddress(
                lib,
                c"nvmlDeviceGetHandleByIndex_v2".as_ptr().cast(),
            )?);
            let load: Load = std::mem::transmute(GetProcAddress(
                lib,
                c"nvmlDeviceGetUtilizationRates".as_ptr().cast(),
            )?);
            let temp: Temp = std::mem::transmute(GetProcAddress(
                lib,
                c"nvmlDeviceGetTemperature".as_ptr().cast(),
            )?);
            let mut handle = 0;
            (init() == 0 && get(0, &mut handle) == 0).then_some((handle, load, temp))
        }))?;
        let mut utilization = [0; 2];
        let mut t = 0;
        if load(handle, &mut utilization) != 0 {
            return None;
        }
        let mut s = format!("  GPU {}%", utilization[0]);
        if temp(handle, 0, &mut t) == 0 {
            s.push_str(&format!(" {t}C"))
        }
        Some(s)
    }
}
