//! Use the same Windows GDI+ drawing and JPEG codec as System.Drawing.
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
            ))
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
