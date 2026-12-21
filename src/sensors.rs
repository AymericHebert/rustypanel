//! Local, read-only telemetry. A slow sensor must never delay USB keepalives.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
#[derive(Default, Clone, Debug)]
pub struct Sample {
    pub cpu: Option<f64>,
    pub cpu_temp: Option<f64>,
    pub gpu: Option<f64>,
    pub gpu_temp: Option<f64>,
}
fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| {
        v.as_str()?
            .split_whitespace()
            .next()?
            .trim_end_matches('%')
            .replace(',', ".")
            .parse()
            .ok()
    })
}
impl Sample {
    fn argus(data: &Value) -> Self {
        let cpu = &data["cpu"];
        let gpu = data["gpus"]
            .as_array()
            .and_then(|list| {
                list.iter()
                    .find(|card| {
                        let name = card["name"].as_str().unwrap_or("").to_lowercase();
                        ["nvidia", "geforce", "rtx"]
                            .iter()
                            .any(|v| name.contains(v))
                    })
                    .or_else(|| list.first())
            })
            .unwrap_or(&Value::Null);
        Self {
            cpu: num(&cpu["usagePercent"]),
            cpu_temp: num(&cpu["packageCelsius"]),
            gpu: num(&gpu["usagePercent"]),
            gpu_temp: num(&gpu["celsius"]),
        }
    }
    fn scan(&mut self, node: &Value, group: &str, nvidia: bool) {
        let name = node["Text"].as_str().unwrap_or("");
        let nvidia = nvidia || name.to_uppercase().contains("NVIDIA");
        if let Some(children) = node["Children"].as_array() {
            for child in children {
                self.scan(child, name, nvidia);
            }
        }
        let Some(value) = num(&node["Value"]) else {
            return;
        };
        match (group, name) {
            ("Load", "CPU Total") => self.cpu = Some(value),
            ("Temperatures", "CPU Package" | "Core (Tctl/Tdie)") => self.cpu_temp = Some(value),
            (
                "Temperatures",
                "Tctl/Tdie" | "Tdie" | "Tctl" | "Package" | "Core Average" | "Core Max",
            ) if self.cpu_temp.is_none() => self.cpu_temp = Some(value),
            ("Load", "GPU Core") if nvidia || self.gpu.is_none() => self.gpu = Some(value),
            ("Temperatures", "GPU Core") if nvidia || self.gpu_temp.is_none() => {
                self.gpu_temp = Some(value)
            }
            _ => (),
        }
    }
    fn lhm() -> Result<Self> {
        let timeout = Duration::from_millis(800);
        let mut socket = TcpStream::connect_timeout(&([127, 0, 0, 1], 8085).into(), timeout)?;
        socket.set_read_timeout(Some(timeout))?;
        socket.set_write_timeout(Some(timeout))?;
        socket.write_all(
            b"GET /data.json HTTP/1.0\r\nHost: localhost:8085\r\nConnection: close\r\n\r\n",
        )?;
        let mut data = String::new();
        socket.take(4194304).read_to_string(&mut data)?;
        let (_, body) = data.split_once("\r\n\r\n").context("No sensor data")?;
        let mut sample = Self::default();
        sample.scan(&serde_json::from_str(body)?, "", false);
        Ok(sample)
    }
}
struct Bridge {
    child: Child,
    rx: Receiver<String>,
    id: u64,
}
impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Bridge {
    fn open(configured: Option<&PathBuf>) -> Result<Self> {
        let exe = configured
            .cloned()
            .filter(|p| p.is_file())
            .or_else(running_argus)
            .or_else(|| {
                [
                    ("ProgramFiles", r"Argus\argus.exe"),
                    ("LOCALAPPDATA", r"Programs\Argus\argus.exe"),
                ]
                .into_iter()
                .filter_map(|(var, sub)| Some(PathBuf::from(std::env::var_os(var)?).join(sub)))
                .find(|p| p.is_file())
            })
            .context("Argus unavailable")?;
        let mut child = Command::new(exe)
            .arg("--mcp")
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let out = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::sync_channel(8);
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut b = Self { child, rx, id: 0 };
        b.call("initialize",json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"RustyPanel","version":"0.2.0"}}))?;
        b.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        Ok(b)
    }
    fn send(&mut self, msg: Value) -> Result<()> {
        writeln!(self.child.stdin.as_mut().unwrap(), "{msg}")?;
        Ok(())
    }
    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.id += 1;
        self.send(json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}))?;
        let start = Instant::now();
        loop {
            let line = self
                .rx
                .recv_timeout(Duration::from_secs(3).saturating_sub(start.elapsed()))?;
            let mut data: Value = serde_json::from_str(&line)?;
            if data["id"] == self.id {
                ensure!(data["result"].is_object(), "Argus error");
                return Ok(data["result"].take());
            }
        }
    }
    fn read(&mut self) -> Result<Sample> {
        let result = self.call("tools/call", json!({"name":"get_overview","arguments":{}}))?;
        let raw = result["content"][0]["text"]
            .as_str()
            .context("No overview")?;
        Ok(Sample::argus(&serde_json::from_str(raw)?))
    }
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemTimes(idle: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
}
pub struct Monitor {
    stop: mpsc::Sender<()>,
    rx: Receiver<Sample>,
    latest: Sample,
}
impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}
impl Monitor {
    pub fn start(configured: Option<PathBuf>) -> Self {
        let (stop, done) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut last = None;
            let mut bridge = None;
            let mut retry = Instant::now();
            loop {
                if bridge.is_none() && Instant::now() >= retry {
                    bridge = Bridge::open(configured.as_ref()).ok();
                    retry = Instant::now() + Duration::from_secs(15);
                }
                let mut s = bridge
                    .as_mut()
                    .and_then(|b| b.read().ok())
                    .unwrap_or_else(|| {
                        bridge = None;
                        Sample::default()
                    });
                if s.cpu_temp.is_none()
                    && let Ok(other) = Sample::lhm()
                {
                    s.cpu_temp = other.cpu_temp;
                    s.cpu = s.cpu.or(other.cpu);
                    s.gpu = s.gpu.or(other.gpu);
                    s.gpu_temp = s.gpu_temp.or(other.gpu_temp);
                }
                let (mut a, mut b, mut c) = (0u64, 0u64, 0u64);
                if unsafe { GetSystemTimes(&mut a, &mut b, &mut c) } != 0 {
                    if let Some((idle, total)) = last {
                        let dt = (b + c).saturating_sub(total).max(1);
                        s.cpu.get_or_insert(
                            100.0 - 100.0 * a.saturating_sub(idle).min(dt) as f64 / dt as f64,
                        );
                    }
                    last = Some((a, b + c));
                }
                if (s.gpu.is_none() || s.gpu_temp.is_none())
                    && let Some((load, temp)) = gpu()
                {
                    s.gpu = s.gpu.or(load);
                    s.gpu_temp = s.gpu_temp.or(temp);
                }
                if tx.send(s).is_err() || done.recv_timeout(Duration::from_secs(1)).is_ok() {
                    break;
                }
            }
        });
        Self {
            stop,
            rx,
            latest: Sample::default(),
        }
    }
    pub fn sample(&mut self) -> &Sample {
        if let Some(value) = self.rx.try_iter().last() {
            self.latest = value
        }
        &self.latest
    }
}
#[test]
fn sensor_formats() {
    let a = Sample::argus(
        &json!({"cpu":{"packageCelsius":68},"gpus":[{"name":"integrated"},{"name":"NVIDIA","usagePercent":54}]}),
    );
    assert_eq!((a.cpu_temp, a.gpu), (Some(68.), Some(54.)));
    let mut b = Sample::default();
    b.scan(
        &json!({"Text":"Temperatures","Children":[{"Text":"CPU Package","Value":"65,5 °C"}]}),
        "",
        false,
    );
    assert_eq!(b.cpu_temp, Some(65.5));
}
fn gpu() -> Option<(Option<f64>, Option<f64>)> {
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
        let g = (load(handle, &mut utilization) == 0).then_some(utilization[0] as f64);
        let temperature = (temp(handle, 0, &mut t) == 0).then_some(t as f64);
        Some((g, temperature))
    }
}

fn running_argus() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::{
        Foundation::*,
        System::{Diagnostics::ToolHelp::*, Threading::*},
    };
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut available = Process32FirstW(snapshot, &mut entry);
        let mut found = None;
        while available != 0 {
            let end = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..end]).eq_ignore_ascii_case("argus.exe") {
                let process =
                    OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
                if !process.is_null() {
                    let mut buf = vec![0; 32768];
                    let mut n = buf.len() as u32;
                    if QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut n) != 0 {
                        found = Some(PathBuf::from(std::ffi::OsString::from_wide(
                            &buf[..n as usize],
                        )));
                    }
                    CloseHandle(process);
                    if found.is_some() {
                        break;
                    }
                }
            }
            available = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
        found
    }
}
