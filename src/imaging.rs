//! Use the same Windows GDI+ drawing and JPEG codec as System.Drawing.
use crate::model::Style;
use anyhow::{Result, ensure};
use std::result::Result::Ok;
use std::{ffi::c_void, ptr::null_mut};
use windows_sys::{
    Win32::{
        Graphics::GdiPlus::*,
        System::{Com::StructuredStorage::*, Memory::*},
    },
    core::GUID,
};

fn check(code: i32) -> Result<()> {
    ensure!(code == 0, "GDI+ status {code}");
    Ok(())
}
struct Bitmap(*mut GpBitmap);
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            GdipDisposeImage(self.0.cast());
        }
    }
}
struct Stream(*mut c_void);
impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            // Release is the third method of every IUnknown vtable.
            let table = *(self.0 as *const *const *const c_void);
            let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(*table.add(2));
            release(self.0);
        }
    }
}
fn jpeg(image: *mut GpImage, q: u32) -> Result<Vec<u8>> {
    let codec = GUID::from_u128(0x557cf401_1a04_11d3_9a73_0000f81ef32e);
    let mut quality = q;
    let params = EncoderParameters {
        Count: 1,
        Parameter: [EncoderParameter {
            Guid: EncoderQuality,
            NumberOfValues: 1,
            Type: EncoderParameterValueTypeLong as u32,
            Value: (&mut quality as *mut u32).cast(),
        }],
    };
    unsafe {
        let mut raw = null_mut();
        ensure!(
            CreateStreamOnHGlobal(null_mut(), 1, &mut raw) >= 0,
            "Cannot create JPEG stream"
        );
        let stream = Stream(raw);
        check(GdipSaveImageToStream(image, stream.0, &codec, &params))?;
        let mut mem = null_mut();
        ensure!(
            GetHGlobalFromStream(stream.0, &mut mem) >= 0,
            "Cannot read JPEG stream"
        );
        let len = GlobalSize(mem);
        let ptr = GlobalLock(mem);
        ensure!(!ptr.is_null(), "Empty JPEG stream");
        let mut out = std::slice::from_raw_parts(ptr.cast::<u8>(), len).to_vec();
        GlobalUnlock(mem);
        let end = out
            .windows(2)
            .rposition(|s| s == [255, 217])
            .ok_or_else(|| anyhow::anyhow!("Incomplete JPEG"))?;
        out.truncate(end + 2);
        Ok(out)
    }
}
pub fn render(
    im: &image::DynamicImage,
    w: u32,
    h: u32,
    rotation: u16,
    limit: usize,
    quality: &mut u32,
) -> Result<Vec<u8>> {
    render_stats(im, w, h, rotation, limit, quality, None)
}
pub fn render_stats(
    im: &image::DynamicImage,
    w: u32,
    h: u32,
    rotation: u16,
    limit: usize,
    quality: &mut u32,
    stats: Option<(&crate::sensors::Sample, u32, bool, Style)>,
) -> Result<Vec<u8>> {
    static INIT: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    check(*INIT.get_or_init(|| unsafe {
        let mut token = 0;
        GdiplusStartup(
            &mut token,
            &GdiplusStartupInput {
                GdiplusVersion: 1,
                ..Default::default()
            },
            null_mut(),
        )
    }))?;
    let mut rgba = im.to_rgba8();
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2)
    }
    let (sw, sh) = (rgba.width() as i32, rgba.height() as i32);
    let (w, h) = (w as i32, h as i32);
    let scale = (w as f64 / sw as f64).max(h as f64 / sh as f64);
    let (dw, dh) = (
        (sw as f64 * scale).ceil() as i32,
        (sh as f64 * scale).ceil() as i32,
    );
    unsafe {
        let mut p = null_mut();
        check(GdipCreateBitmapFromScan0(
            sw,
            sh,
            sw * 4,
            0x26200a,
            rgba.as_ptr(),
            &mut p,
        ))?;
        let src = Bitmap(p);
        check(GdipCreateBitmapFromScan0(
            w,
            h,
            0,
            0x21808,
            null_mut(),
            &mut p,
        ))?;
        let dst = Bitmap(p);
        let mut g = null_mut();
        check(GdipGetImageGraphicsContext(dst.0.cast(), &mut g))?;
        let mut attr = null_mut();
        let result = (|| -> Result<()> {
            check(GdipGraphicsClear(g, 0xff000000))?;
            check(GdipSetInterpolationMode(
                g,
                InterpolationModeHighQualityBicubic,
            ))?;
            check(GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality))?;
            check(GdipCreateImageAttributes(&mut attr))?;
            check(GdipSetImageAttributesWrapMode(
                attr,
                WrapModeTileFlipXY,
                0,
                0,
            ))?;
            check(GdipDrawImageRectRectI(
                g,
                src.0.cast(),
                (w - dw) / 2,
                (h - dh) / 2,
                dw,
                dh,
                0,
                0,
                sw,
                sh,
                UnitPixel,
                attr,
                0,
                null_mut(),
            ))?;
            if let Some((sample, size, top, style)) = stats {
                paint_overlay(g, w, h, sample, size, top, style)?;
            }
            Ok(())
        })();
        if !attr.is_null() {
            GdipDisposeImageAttributes(attr);
        }
        GdipDeleteGraphics(g);
        result?;
        if rotation != 0 {
            check(GdipImageRotateFlip(dst.0.cast(), (rotation / 90) as i32))?;
        }
        loop {
            let bytes = jpeg(dst.0.cast(), *quality)?;
            if bytes.len() <= limit || *quality <= 10 {
                return Ok(bytes);
            }
            *quality -= 5;
        }
    }
}
#[test]
fn gdiplus_roundtrip() {
    let img = image::DynamicImage::new_rgb8(150, 100);
    let data = render(&img, 480, 320, 90, 81920, &mut 92).unwrap();
    assert_eq!(&data[..2], &[255, 216]);
    let out = image::load_from_memory(&data).unwrap();
    assert_eq!((out.width(), out.height()), (320, 480));
}

#[derive(PartialEq)]
struct OverlayKey {
    width: i32,
    height: i32,
    size: u32,
    top: bool,
    style: Style,
    readings: [Option<i32>; 4],
}
fn paint_overlay(
    g: *mut GpGraphics,
    w: i32,
    h: i32,
    s: &crate::sensors::Sample,
    size: u32,
    top: bool,
    style: Style,
) -> Result<()> {
    thread_local! {static OVERLAY:std::cell::RefCell<Option<(OverlayKey,Bitmap)>>=const{std::cell::RefCell::new(None)};}
    let key = OverlayKey {
        width: w,
        height: h,
        size,
        top,
        style,
        readings: [s.cpu, s.cpu_temp, s.gpu, s.gpu_temp].map(|v| v.map(|n| n.round() as i32)),
    };
    OVERLAY.with(|entry| unsafe {
        let mut entry = entry.borrow_mut();
        if entry.as_ref().is_none_or(|(old, _)| *old != key) {
            let mut bitmap = null_mut();
            check(GdipCreateBitmapFromScan0(
                w,
                h,
                0,
                0x26200a,
                null_mut(),
                &mut bitmap,
            ))?;
            let bitmap = Bitmap(bitmap);
            let mut graphics = null_mut();
            check(GdipGetImageGraphicsContext(bitmap.0.cast(), &mut graphics))?;
            let result = check(GdipGraphicsClear(graphics, 0))
                .and_then(|_| draw_stats(graphics, w, h, s, size, top, style));
            GdipDeleteGraphics(graphics);
            result?;
            *entry = Some((key, bitmap));
        }
        check(GdipDrawImageRectI(
            g,
            entry.as_ref().unwrap().1.0.cast(),
            0,
            0,
            w,
            h,
        ))
    })
}
fn draw_stats(
    g: *mut GpGraphics,
    w: i32,
    h: i32,
    sample: &crate::sensors::Sample,
    size: u32,
    top: bool,
    style: Style,
) -> Result<()> {
    let unit = w.min(h) as f32 / 480.0 * size as f32 / 100.0;
    let height = 104.0 * unit;
    let y = if top { 0.0 } else { h as f32 - height };
    let width = w as f32;
    let accent = 0xff000000 | style.accent;
    let fill = |color, x, y, w, h| unsafe {
        let mut brush = null_mut();
        check(GdipCreateSolidFill(color, &mut brush))?;
        let result = check(GdipFillRectangle(g, brush.cast(), x, y, w, h));
        GdipDeleteBrush(brush.cast());
        result
    };
    let text = |value: String,
                family: &str,
                style: i32,
                px: f32,
                color: u32,
                x: f32,
                y: f32,
                width: f32,
                right: bool| unsafe {
        let family_name: Vec<_> = family.encode_utf16().chain([0]).collect();
        let mut family = null_mut();
        let mut font = null_mut();
        let mut brush = null_mut();
        let mut fmt = null_mut();
        let result = (|| {
            check(GdipCreateFontFamilyFromName(
                family_name.as_ptr(),
                null_mut(),
                &mut family,
            ))?;
            check(GdipCreateFont(
                family,
                px * unit,
                style,
                UnitPixel,
                &mut font,
            ))?;
            check(GdipCreateSolidFill(color, &mut brush))?;
            check(GdipCreateStringFormat(0, 0, &mut fmt))?;
            if right {
                check(GdipSetStringFormatAlign(fmt, StringAlignmentFar))?;
            }
            let chars: Vec<_> = value.encode_utf16().collect();
            let rect = RectF {
                X: x,
                Y: y,
                Width: width,
                Height: px * unit * 1.55,
            };
            check(GdipDrawString(
                g,
                chars.as_ptr(),
                chars.len() as i32,
                font,
                &rect,
                fmt,
                brush.cast(),
            ))
        })();
        if !fmt.is_null() {
            GdipDeleteStringFormat(fmt);
        }
        if !brush.is_null() {
            GdipDeleteBrush(brush.cast());
        }
        if !font.is_null() {
            GdipDeleteFont(font);
        }
        if !family.is_null() {
            GdipDeleteFontFamily(family);
        }
        result
    };
    unsafe {
        check(GdipSetTextRenderingHint(
            g,
            TextRenderingHintAntiAliasGridFit,
        ))?;
    }
    let alpha = if style.opacity == 73 {
        185
    } else {
        style.opacity as u32 * 255 / 100
    };
    fill((alpha << 24) | 0x08040e, 0.0, y, width, height)?;
    let stroke = (3.0 * unit).max(2.0);
    fill(
        accent,
        0.0,
        if top { height - stroke } else { y },
        width,
        stroke,
    )?;
    let both = style.cpu.visible() && style.gpu.visible();
    let col = if both { width / 2. } else { width };
    let pad = 22.0 * unit;
    if both {
        fill(
            0x46000000 | style.accent,
            col - unit,
            y + 16. * unit,
            (2. * unit).max(1.),
            height - 32. * unit,
        )?;
    }
    for (name, x, temp, load, m) in [
        ("CPU", 0., sample.cpu_temp, sample.cpu, style.cpu),
        (
            "GPU",
            if both { col } else { 0. },
            sample.gpu_temp,
            sample.gpu,
            style.gpu,
        ),
    ] {
        if !m.visible() {
            continue;
        }
        let dy = if m.bar { 0. } else { 6. };
        let label_y = if m.temperature || m.usage {
            12. + dy
        } else {
            34.
        };
        text(
            name.into(),
            "Segoe UI Semibold",
            0,
            17.,
            accent,
            x + pad,
            y + label_y * unit,
            col - pad,
            false,
        )?;
        let pixels = if both && m.temperature && m.usage {
            40.0_f32.min(col / unit / 5.5)
        } else {
            40.
        };
        if m.temperature {
            text(
                temp.map_or("--°".into(), |v| format!("{v:.0}°")),
                "Segoe UI",
                1,
                pixels,
                0xffffffff,
                x + pad - 3. * unit,
                y + (30. + dy) * unit,
                col - pad,
                false,
            )?;
        }
        if m.usage {
            let v = load.map_or("--%".into(), |v| format!("{v:.0}%"));
            if m.temperature {
                text(
                    v,
                    "Segoe UI Semibold",
                    0,
                    pixels * 0.55,
                    0xffdcdcdc,
                    x,
                    y + (44. + dy) * unit,
                    col - pad,
                    true,
                )?;
            } else {
                text(
                    v,
                    "Segoe UI",
                    1,
                    40.,
                    0xffffffff,
                    x + pad - 3. * unit,
                    y + (30. + dy) * unit,
                    col - pad,
                    false,
                )?;
            }
        }
        if m.bar {
            let by = y + height - 18. * unit;
            let bw = col - 2. * pad;
            fill(0x3cffffff, x + pad, by, bw, 6. * unit)?;
            if let Some(load) = load {
                fill(
                    accent,
                    x + pad,
                    by,
                    bw * (load.clamp(0., 100.) as f32 / 100.),
                    6. * unit,
                )?;
            }
        }
    }
    Ok(())
}

#[test]
fn stats_bar_on_either_edge() {
    let img = image::DynamicImage::new_rgb8(480, 480);
    let sample = crate::sensors::Sample {
        cpu: Some(50.),
        cpu_temp: Some(65.),
        ..Default::default()
    };
    for top in [true, false] {
        let bytes = render_stats(
            &img,
            480,
            480,
            0,
            81920,
            &mut 92,
            Some((&sample, 100, top, Style::default())),
        )
        .unwrap();
        let frame = image::load_from_memory(&bytes).unwrap().into_rgb8();
        let y = if top { 88 } else { 464 };
        let bar = frame.get_pixel(40, y).0;
        assert!(
            bar[0] > 140 && bar[2] > 190 && bar[1] < 160,
            "missing usage bar {bar:?}"
        );
        assert!(frame.get_pixel(40, 479 - y).0.iter().all(|v| *v < 16));
    }
}

#[test]
fn style_invalidates_overlay_and_respects_mounted_edge() {
    let img = image::DynamicImage::new_rgb8(480, 480);
    let sample = crate::sensors::Sample {
        cpu: Some(50.),
        gpu: Some(25.),
        ..Default::default()
    };
    let mut style = Style::default();
    for (top, accent) in [(false, 0xbe78ff), (false, 0x00ff00), (true, 0x00ff00)] {
        style.accent = accent;
        style.gpu.enabled = false;
        let raw = render_stats(
            &img,
            480,
            480,
            270,
            81920,
            &mut 94,
            Some((&sample, 100, top, style)),
        )
        .unwrap();
        let upright = image::load_from_memory(&raw)
            .unwrap()
            .rotate90()
            .into_rgb8();
        let y = if top { 88 } else { 464 };
        let px = upright.get_pixel(180, y);
        assert_eq!(px[1] > 180, accent == 0x00ff00);
        assert!(upright.get_pixel(180, 479 - y).0.iter().all(|&x| x < 20));
    }
}
