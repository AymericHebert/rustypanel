//! One decoder per open source. The UI only submits intent and accepts
//! the newest generation. No USB handle or settings file enters this thread.
use crate::{
    imaging,
    media::{self, Timeline},
    model::{Display, Mount},
    sensors::Sample,
};
use anyhow::{Context, Result};
use image::{DynamicImage, RgbaImage};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
};

pub struct Frame {
    pub source: (u32, u32),
    pub thumb: RgbaImage,
    pub screen: RgbaImage,
    pub timeline: Arc<Timeline>,
}

struct Request {
    id: u64,
    index: usize,
    display: Display,
}

pub struct Preview {
    tx: Sender<Request>,
    rx: Receiver<(u64, Result<Frame>)>,
    generation: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    pub pending: bool,
}
impl Drop for Preview {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
fn bgra(im: DynamicImage) -> RgbaImage {
    let mut buf = im.into_rgba8();
    for pixel in buf.chunks_exact_mut(4) {
        pixel.swap(0, 2)
    }
    buf
}
fn render(
    im: &DynamicImage,
    target: Mount,
    display: &Display,
    timeline: Arc<Timeline>,
) -> Result<Frame> {
    let source = (im.width(), im.height());
    let (w, h) = target.canvas(display.profile.rotation);
    let rotation = target.relative(display.profile.rotation);
    let canvas = media::compose(im, display, w, h);
    let sample = Sample {
        cpu: Some(32.),
        cpu_temp: Some(54.),
        gpu: Some(76.),
        gpu_temp: Some(68.),
    };
    let stats = display
        .has_stats()
        .then_some((&sample, display.size, display.top, display.style));
    let jpeg = imaging::render_stats(&canvas, w, h, rotation, usize::MAX, &mut 94, stats)?;
    let screen = bgra(image::load_from_memory(&jpeg)?.thumbnail(580, 480));
    Ok(Frame {
        source,
        thumb: bgra(im.thumbnail(360, 220)),
        screen,
        timeline,
    })
}
impl Preview {
    pub fn new(path: PathBuf, target: Mount) -> Self {
        let (tx, requests) = mpsc::channel::<Request>();
        let (frames, rx) = mpsc::sync_channel(1);
        let generation = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let current = generation.clone();
        std::thread::spawn(move || {
            let timeline = Timeline::open(&path, &cancelled).map(Arc::new);
            let mut iter = None;
            let mut next = 0;
            let mut decoded = None;
            while let Ok(first) = requests.recv() {
                let req = requests.try_iter().last().unwrap_or(first);
                let stale = || {
                    cancelled.load(Ordering::Acquire) || current.load(Ordering::Acquire) != req.id
                };
                if stale() {
                    continue;
                }
                let result = (|| -> Result<Frame> {
                    let times = timeline.as_ref().map_err(|e| anyhow::anyhow!("{e:#}"))?;
                    if req.index + 1 != next || decoded.is_none() {
                        if iter.is_none()
                            || req.index < next
                            || (times.video && req.index > next + 3)
                        {
                            decoded = None;
                            next = if times.video { req.index } else { 0 };
                            iter = Some(media::source(&path, next)?);
                        }
                        while next <= req.index {
                            if stale() {
                                anyhow::bail!("Superseded")
                            }
                            let frame = iter
                                .as_mut()
                                .unwrap()
                                .next()
                                .context("No frame at this position")??;
                            decoded = Some(frame.0);
                            next += 1;
                        }
                    }
                    if stale() {
                        anyhow::bail!("Superseded")
                    }
                    render(
                        decoded.as_ref().unwrap(),
                        target,
                        &req.display,
                        times.clone(),
                    )
                })();
                if !stale() && frames.send((req.id, result)).is_err() {
                    break;
                }
            }
        });
        Self {
            tx,
            rx,
            generation,
            stop,
            pending: false,
        }
    }
    pub fn request(&mut self, index: usize, display: &Display, original: bool) {
        let id = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let mut display = display.clone();
        if original {
            display.set_crop(None)
        }
        self.pending = self.tx.send(Request { id, index, display }).is_ok();
    }
    pub fn poll(&mut self) -> Option<Result<Frame>> {
        for (id, result) in self.rx.try_iter() {
            if id == self.generation.load(Ordering::Acquire) {
                self.pending = false;
                return Some(result);
            }
        }
        None
    }
}
