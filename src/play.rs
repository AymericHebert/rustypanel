use crate::{device::Device, media::*, model::*};
use anyhow::{Result, ensure};
use font8x8::UnicodeFonts;
use std::{
    io::{Read, Seek, Write},
    sync::{Arc, Mutex, mpsc::Receiver},
    time::{Duration, Instant},
};
pub type Status = Arc<Mutex<String>>;
pub struct Job {
    pub display: Display,
    pub test: bool,
    pub excluded: Vec<(u16, u16)>,
    pub status: Status,
    pub resolution: Arc<Mutex<Option<(u32, u32)>>>,
}
impl Job {
    fn set(&self, msg: &str) {
        *self.status.lock().unwrap() = msg.to_string()
    }
    pub fn run(&self, stop: Receiver<()>) {
        while matches!(stop.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty))
            && self.display.enabled
        {
            match self.play(&stop) {
                Ok(()) => break,
                Err(e) => self.set(&e.to_string()),
            }
            if self.test
                || !matches!(
                    stop.recv_timeout(Duration::from_secs(4)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                )
            {
                break;
            }
        }
    }
    fn play(&self, stop: &Receiver<()>) -> Result<()> {
        let d = &self.display;
        let p = &d.profile;
        if !self.test && d.file.is_none() {
            loop {
                let found = crate::device::devices().into_iter().any(|(v, id)| {
                    v == p.vid && p.pid.map_or(!self.excluded.contains(&(v, id)), |x| x == id)
                });
                self.set(if found {
                    "Connected · choose wallpaper"
                } else {
                    "Disconnected"
                });
                if !matches!(
                    stop.recv_timeout(Duration::from_secs(4)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    return Ok(());
                }
            }
        }
        // Let the previous writer release its USB handle after a profile change.
        if !matches!(
            stop.recv_timeout(Duration::from_millis(180)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ) {
            return Ok(());
        }
        let mut dev = Device::open(p, &self.excluded)?;
        let (width, height) = dev.size;
        *self.resolution.lock().unwrap() = Some(dev.size);
        let angle = p.rotation.unwrap_or(dev.angle);
        let mut clock = Cpu::default();
        let mut source: Frames = if self.test {
            Box::new(std::iter::once(Ok((pattern(width, height), 0))))
        } else if let Some(file) = &d.file {
            frames(file, width, height)?
        } else {
            self.set("Connected · choose wallpaper");
            return Ok(());
        };
        let mut cache = tempfile::tempfile()?;
        let mut index = Vec::new();
        let mut cursor = 0;
        let mut preparing = true;
        let mut frame = vec![];
        let mut wait = 0;
        let mut duration = 0u32;
        loop {
            let start = Instant::now();
            if !matches!(stop.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)) {
                return Ok(());
            }
            if preparing {
                if let Some(item) = source.next() {
                    let (im, delay) = item?;
                    wait = delay;
                    let scale = if delay > 0
                        && p.protocol == Protocol::LovingCool
                        && width.max(height) >= 1024
                    {
                        2
                    } else {
                        1
                    };
                    let (w, h) = canvas(width, height, dev.angle, angle);
                    let rgb = fit(&im, w / scale, h / scale, &d.fit);
                    let limit = if delay > 0 {
                        dev.limit.min(300000)
                    } else {
                        dev.limit
                    };
                    let jpg = encode(&rgb, angle, limit)?;
                    frame = if d.stats {
                        jpg
                    } else {
                        packet(&jpg, &p.protocol, dev.modern)
                    };
                    let pos = cache.stream_position()?;
                    ensure!(pos < 640 * 1024 * 1024, "Frame cache limit reached");
                    cache.write_all(&frame)?;
                    index.push((pos, frame.len(), delay, limit));
                    if delay == 0 || index.len() == 1800 {
                        preparing = false;
                        source = Box::new(std::iter::empty())
                    }
                } else {
                    preparing = false;
                }
            }
            if !preparing {
                ensure!(!index.is_empty(), "No media frames decoded");
                let (pos, len, ms, _) = index[cursor];
                wait = ms;
                if index.len() > 1 {
                    cache.seek(std::io::SeekFrom::Start(pos))?;
                    frame.resize(len, 0);
                    cache.read_exact(&mut frame)?;
                }
                cursor = (cursor + 1) % index.len();
            }
            if d.stats && !self.test {
                let im = image::load_from_memory(&frame)?;
                let mut canvas = match angle {
                    90 => im.rotate270(),
                    180 => im.rotate180(),
                    270 => im.rotate90(),
                    _ => im,
                }
                .to_rgb8();
                clock.draw(&mut canvas);
                let jpg = encode(&canvas.into(), angle, index.last().unwrap().3)?;
                dev.send(&packet(&jpg, &p.protocol, dev.modern))?
            } else {
                dev.send(&frame)?
            }
            self.set(if self.test {
                "Test pattern sent"
            } else {
                "Playing"
            });
            let min = if width.max(height) < 1024 { 100 } else { 20 };
            duration = duration.saturating_add(if wait == 0 { 1000 } else { wait.max(min) });
            while duration > 0 {
                let ms = duration.min(1000);
                duration -= ms;
                if !matches!(
                    stop.recv_timeout(
                        Duration::from_millis(ms as u64)
                            .saturating_sub(start.elapsed().min(Duration::from_millis(200)))
                    ),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    return Ok(());
                }
                if duration > 0 && !d.stats {
                    dev.send(&frame)?
                }
            }
        }
    }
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
    fn draw(&mut self, im: &mut image::RgbImage) {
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
                self.last = Some((a, b + c, Instant::now()))
            }
        }
        let s = (im.height() / 100).max(1).min((im.width() / 80).max(1));
        let y = im.height() - 12 * s;
        for (i, c) in self.label.chars().enumerate() {
            if let Some(bits) = font8x8::BASIC_FONTS.get(c) {
                for dy in 0..12 * s {
                    for dx in 0..8 * s {
                        let x = i as u32 * 8 * s + dx;
                        if x >= im.width() {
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
}
