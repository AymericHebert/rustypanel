use crate::model::*;
use anyhow::{Context, Result, bail, ensure};
use serialport::{SerialPort, SerialPortType};
use std::{
    ffi::c_void,
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    os::windows::io::AsRawHandle,
    thread::sleep,
    time::{Duration, Instant},
};

type Handle = *mut c_void;
#[repr(C)]
#[derive(Default)]
struct Pipe {
    kind: u32,
    id: u8,
    max: u16,
    interval: u8,
}
#[link(name = "winusb")]
unsafe extern "system" {
    fn WinUsb_Initialize(file: Handle, h: *mut Handle) -> i32;
    fn WinUsb_Free(h: Handle) -> i32;
    fn WinUsb_QueryPipe(h: Handle, alt: u8, index: u8, pipe: *mut Pipe) -> i32;
    fn WinUsb_SetPipePolicy(h: Handle, pipe: u8, policy: u32, len: u32, val: *const u32) -> i32;
    fn WinUsb_WritePipe(
        h: Handle,
        pipe: u8,
        data: *const u8,
        len: u32,
        n: *mut u32,
        o: Handle,
    ) -> i32;
    fn WinUsb_ReadPipe(h: Handle, pipe: u8, data: *mut u8, len: u32, n: *mut u32, o: Handle)
    -> i32;
}
#[link(name = "cfgmgr32")]
unsafe extern "system" {
    fn CM_Get_Device_Interface_List_SizeW(
        n: *mut u32,
        guid: *const u32,
        id: *const u16,
        flags: u32,
    ) -> u32;
    fn CM_Get_Device_Interface_ListW(
        guid: *const u32,
        id: *const u16,
        buf: *mut u16,
        n: u32,
        flags: u32,
    ) -> u32;
}
fn paths() -> Vec<String> {
    let guid = [0xa5dcbf10, 0x11d26530, 0xc0001f90, 0xed51b94f];
    let mut n = 0;
    unsafe {
        if CM_Get_Device_Interface_List_SizeW(&mut n, guid.as_ptr(), std::ptr::null(), 0) != 0 {
            return vec![];
        }
        let mut buf = vec![0; n as usize];
        if CM_Get_Device_Interface_ListW(guid.as_ptr(), std::ptr::null(), buf.as_mut_ptr(), n, 0)
            != 0
        {
            return vec![];
        }
        buf.split(|&u| u == 0)
            .filter(|v| !v.is_empty())
            .map(|v| String::from_utf16_lossy(v).to_ascii_lowercase())
            .collect()
    }
}
struct Bulk {
    _file: std::fs::File,
    h: Handle,
    input: u8,
    output: u8,
    missed: u8,
}
impl Drop for Bulk {
    fn drop(&mut self) {
        unsafe {
            WinUsb_Free(self.h);
        }
    }
}
impl Bulk {
    fn open(p: &Profile) -> Result<Self> {
        let id = format!(
            "vid_{:04x}&pid_{:04x}",
            p.vid,
            p.pid.context("Missing USB ID")?
        );
        let path = paths()
            .into_iter()
            .find(|x| x.contains(&id))
            .context("Disconnected")?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(0x40000000)
            .open(path)
            .context("Cannot open LCD. Close TRCC")?;
        let mut h = std::ptr::null_mut();
        // All calls are synchronous. The file and interface live until this worker drops Bulk.
        unsafe {
            ensure!(
                WinUsb_Initialize(file.as_raw_handle(), &mut h) != 0,
                "WinUSB unavailable"
            );
            let mut b = Self {
                _file: file,
                h,
                input: 0,
                output: 0,
                missed: 0,
            };
            for i in 0..32 {
                let mut pipe = Pipe::default();
                if WinUsb_QueryPipe(h, 0, i, &mut pipe) == 0 {
                    break;
                }
                if pipe.kind == 2 {
                    if pipe.id & 128 != 0 {
                        if b.input == 0 {
                            b.input = pipe.id
                        }
                    } else if b.output == 0 {
                        b.output = pipe.id
                    }
                }
            }
            ensure!(b.input != 0 && b.output != 0, "Missing bulk endpoints");
            for (id, timeout) in [(b.input, 1000), (b.output, 5000)] {
                ensure!(
                    WinUsb_SetPipePolicy(h, id, 3, 4, &timeout) != 0,
                    "USB timeout setup failed"
                )
            }
            Ok(b)
        }
    }
    fn write(&self, data: &[u8]) -> Result<()> {
        for chunk in data.chunks(4096) {
            let mut n = 0;
            ensure!(
                unsafe {
                    WinUsb_WritePipe(
                        self.h,
                        self.output,
                        chunk.as_ptr(),
                        chunk.len() as u32,
                        &mut n,
                        std::ptr::null_mut(),
                    )
                } != 0
                    && n as usize == chunk.len(),
                "USB write failed"
            )
        }
        Ok(())
    }
    fn read(&self) -> Result<Vec<u8>> {
        let mut buf = vec![0; 512];
        let mut n = 0;
        ensure!(
            unsafe {
                WinUsb_ReadPipe(
                    self.h,
                    self.input,
                    buf.as_mut_ptr(),
                    512,
                    &mut n,
                    std::ptr::null_mut(),
                )
            } != 0
                && n > 0,
            "No USB reply"
        );
        buf.truncate(n as usize);
        Ok(buf)
    }
}
enum Link {
    #[cfg(test)]
    Capture(Vec<Vec<u8>>),
    Serial(Box<dyn SerialPort>, f32, Instant),
    Usb(Bulk),
}
pub struct Device {
    link: Link,
    pub angle: u16,
    pub size: (u32, u32),
    pub limit: usize,
    pub modern: bool,
}
impl Device {
    pub fn open(display: &Display, recovery: &mut crate::recovery::Recovery) -> Result<Self> {
        let p = &display.profile;
        if p.protocol == Protocol::Thermalright {
            let b = Bulk::open(p)?;
            let mut hello = [0u8; 2048];
            hello[0] = 2;
            hello[1] = 255;
            hello[8] = 1;
            b.write(&hello)?;
            let r = b.read()?;
            ensure!(
                r.len() >= 45 && r[..2] == [3, 255] && r[8] == 1,
                "Unexpected Thermalright reply"
            );
            let w = u32::from_le_bytes(r[24..28].try_into()?);
            let h = u32::from_le_bytes(r[28..32].try_into()?).saturating_sub(r[44] as u32);
            let (w, h) = if (64..=4096).contains(&w) && (64..=4096).contains(&h) {
                (w, h)
            } else {
                (1920, 462)
            };
            return Ok(Self {
                link: Link::Usb(b),
                size: (w, h),
                angle: if w == 1920 && h == 462 && r[22] == 4 {
                    180
                } else {
                    0
                },
                limit: 400000,
                modern: false,
            });
        }
        let port=serialport::available_ports()?.into_iter().find(|d|matches!(&d.port_type,SerialPortType::UsbPort(u) if u.vid==p.vid && !display.exclude.contains(&(u.vid,u.pid)) && p.pid.is_none_or(|id|id==u.pid) && display.port.as_ref().is_none_or(|port|port.eq_ignore_ascii_case(&d.port_name)))).context("Disconnected")?;
        let SerialPortType::UsbPort(info) = port.port_type else {
            bail!("Invalid USB port")
        };
        let name = port.port_name;
        match Self::open_serial(&name, p) {
            Ok(device) => {
                recovery.opened(&name, info.vid, info.pid);
                Ok(device)
            }
            Err(error) => {
                let hint = recovery.recover(&name, info.vid, info.pid)?;
                bail!(
                    "{name}: {error:#}{}",
                    hint.map(|v| format!(" · {v}")).unwrap_or_default()
                )
            }
        }
    }
    fn open_serial(name: &str, p: &Profile) -> Result<Self> {
        let mut s = serialport::new(name, 2000000)
            .timeout(Duration::from_millis(100))
            .open()
            .context("Open failed")?;
        s.write_data_terminal_ready(true)?;
        sleep(Duration::from_millis(300));
        s.write_all(&[255, 217, 255, 217])?;
        s.write_all(&[0; 4])?;
        sleep(Duration::from_millis(200));
        s.clear(serialport::ClearBuffer::Input)?;
        s.write_all(&command(6))?;
        let t = Instant::now();
        let mut bytes = vec![];
        let info: serde_json::Value = loop {
            if t.elapsed().as_secs() >= 2 || bytes.len() > 65536 {
                bail!("No valid LCD info reply")
            }
            let mut buf = [0; 4096];
            match s.read(&mut buf) {
                Ok(n) => bytes.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => continue,
                Err(e) => return Err(e.into()),
            }
            if let Some(i) = bytes.iter().position(|&v| v == b'{') {
                if let Some(Ok(v)) = serde_json::Deserializer::from_slice(&bytes[i..])
                    .into_iter()
                    .next()
                {
                    break v;
                }
            }
        };
        let info = crate::lovingcool::Info::parse(&info)?;
        let (w, h) = info.size(p)?;
        let v = info.version;
        let angle = info.angle;
        let model = info.model;
        let kb = if model.contains("10.26") {
            350
        } else if w.max(h) >= 1024 || model.contains("6.67") {
            260
        } else if model.contains("9.16") {
            if v > 2.8 { 120 } else { 90 }
        } else if v > 2.8 {
            80
        } else {
            50
        };
        s.set_timeout(Duration::from_secs(5))?;
        s.write_all(&command(17))?;
        Ok(Self {
            link: Link::Serial(s, v, Instant::now()),
            size: (w, h),
            angle,
            limit: kb * 1024,
            modern: v > 2.8,
        })
    }
    pub fn send(&mut self, b: &[u8]) -> Result<()> {
        match &mut self.link {
            #[cfg(test)]
            Link::Capture(v) => v.push(b.to_vec()),
            Link::Usb(dev) => {
                dev.write(b)?;
                if dev.read().is_err() {
                    dev.missed += 1;
                    ensure!(dev.missed < 3, "LCD stopped responding")
                } else {
                    dev.missed = 0
                }
            }
            Link::Serial(s, _, last) => {
                if last.elapsed().as_millis() >= 1500 {
                    s.write_all(&command(17))?;
                    *last = Instant::now()
                }
                s.write_all(b)?;
                if s.bytes_to_read()? > 0 {
                    s.clear(serialport::ClearBuffer::Input)?
                }
            }
        }
        Ok(())
    }
}
impl Device {
    pub fn port(&self) -> Option<String> {
        match &self.link {
            Link::Serial(s, ..) => s.name(),
            _ => None,
        }
    }
    pub fn shutdown(&mut self) {
        if let Link::Serial(s, v, _) = &mut self.link {
            if *v >= 2.8 {
                let _ = s.write_all(&[255, 217, 255, 217]);
            }
            if *v >= 3.1 {
                let _ = s.write_all(&command(33));
            }
            sleep(Duration::from_millis(100));
        }
    }
}
#[test]
fn switch_gif_and_png_on_txw818() {
    use image::{Delay, Frame, Rgba, RgbaImage, codecs::gif::GifEncoder};
    let dir = tempfile::tempdir().unwrap();
    let gif = dir.path().join("sample.gif");
    let png = dir.path().join("sample.png");
    let mut enc = GifEncoder::new(std::fs::File::create(&gif).unwrap());
    for c in [[255, 0, 0, 255], [0, 255, 0, 255]] {
        enc.encode_frame(Frame::from_parts(
            RgbaImage::from_pixel(32, 64, Rgba(c)),
            0,
            0,
            Delay::from_numer_denom_ms(50, 1),
        ))
        .unwrap();
    }
    drop(enc);
    RgbaImage::from_pixel(48, 32, Rgba([0, 0, 255, 255]))
        .save(&png)
        .unwrap();
    let mut dev = Device {
        link: Link::Capture(vec![]),
        angle: 270,
        size: (480, 480),
        limit: 81920,
        modern: true,
    };
    let mut d = Display::from(Profile::builtins().remove(0));
    let (tx, _rx) = std::sync::mpsc::channel();
    for i in 0..6 {
        eprintln!("Switch {i}");
        d.file = Some(if i % 2 == 0 { gif.clone() } else { png.clone() });
        let mut sent = 0;
        crate::play::stream(&mut dev, &d, &tx, &mut |wait| {
            if !wait.is_zero() {
                sent += 1;
            }
            sent >= 2
        })
        .unwrap();
    }
    let Link::Capture(sent) = dev.link else {
        panic!()
    };
    assert_eq!(sent.len(), 12);
    for (i, buf) in sent.iter().enumerate() {
        let data = &buf[4..buf.len() - 2];
        assert_eq!(buf, &packet(data, &Protocol::LovingCool, true));
        let frame = image::load_from_memory(data).unwrap().into_rgb8();
        assert_eq!(frame.dimensions(), (480, 480));
        assert!(frame.get_pixel(240, 240).0[(i % 4).min(2)] > 220);
    }
}
