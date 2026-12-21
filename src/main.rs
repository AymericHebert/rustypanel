#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code, unused_variables, unused_mut))]
#[cfg(windows)]
mod device;
mod lovingcool;
mod media;
mod model;
#[cfg(windows)]
mod play;
#[cfg(windows)]
mod shell;
use eframe::egui::{self as eg, *};
use model::*;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
const ICON: &[u8] = include_bytes!("../assets/layers.png");
const BLUE: Color32 = Color32::from_rgb(96, 205, 255);
fn main() -> eframe::Result<()> {
    let viewport = ViewportBuilder::default()
        .with_inner_size([1110., 760.])
        .with_min_inner_size([900., 620.])
        .with_icon(eframe::icon_data::from_png_bytes(ICON).unwrap());
    eframe::run_native(
        "RustyPanel",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}
struct Worker {
    display: Display,
    excluded: Vec<(u16, u16)>,
    control: mpsc::Sender<Option<Display>>,
    status: Arc<Mutex<String>>,
    resolution: Arc<Mutex<Option<(u32, u32)>>>,
    handle: Option<std::thread::JoinHandle<()>>,
}
impl Worker {
    fn start(display: Display, test: bool, excluded: Vec<(u16, u16)>) -> Self {
        let (tx, rx) = mpsc::channel::<Option<Display>>();
        let resolution = Arc::new(Mutex::new(None));
        let status = Arc::new(Mutex::new(
            if display.enabled {
                "Checking LCD…"
            } else {
                "Off"
            }
            .to_string(),
        ));
        #[cfg(not(windows))]
        let handle = None;
        #[cfg(windows)]
        let handle;
        #[cfg(windows)]
        {
            let job = play::Job {
                display: display.clone(),
                test,
                excluded: excluded.clone(),
                status: status.clone(),
                resolution: resolution.clone(),
            };
            handle = Some(std::thread::spawn(move || job.run(rx)));
        }
        #[cfg(not(windows))]
        {
            *status.lock().unwrap() = "Windows required".into();
        }
        Self {
            display,
            excluded,
            resolution,
            control: tx,
            status,
            handle,
        }
    }
    fn text(&self) -> String {
        self.status.lock().unwrap().clone()
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.control.send(None);
        drop(self.handle.take());
    }
}
#[derive(Default)]
struct Draft {
    profile: Option<Profile>,
    step: usize,
    vid: String,
    pid: String,
    devices: Vec<(u16, u16)>,
    test: Option<Worker>,
    edit: Option<usize>,
}
struct App {
    cfg: Settings,
    path: PathBuf,
    workers: Vec<Worker>,
    page: usize,
    draft: Draft,
    selected: usize,
    msg: String,
    logo: TextureHandle,
    thumbs: HashMap<PathBuf, Option<TextureHandle>>,
    sender: mpsc::Sender<PathBuf>,
    results: mpsc::Receiver<(PathBuf, anyhow::Result<image::DynamicImage>)>,
    #[cfg(windows)]
    tray: Option<shell::Tray>,
    first: bool,
}
fn texture(c: &Context, img: &image::DynamicImage) -> TextureHandle {
    let rgba = img.to_rgba8();
    c.load_texture(
        "media",
        ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], &rgba),
        TextureOptions::LINEAR,
    )
}
fn primary(ui: &mut Ui, text: &str) -> Response {
    ui.add(
        Button::new(RichText::new(text).strong().color(Color32::BLACK))
            .fill(BLUE)
            .min_size(vec2(108., 32.))
            .corner_radius(6),
    )
}
fn card(ui: &Ui) -> Frame {
    Frame::new()
        .inner_margin(16)
        .corner_radius(10)
        .fill(if ui.visuals().dark_mode {
            Color32::from_gray(39)
        } else {
            Color32::WHITE
        })
        .stroke(Stroke::new(
            1.,
            ui.visuals().widgets.noninteractive.bg_stroke.color,
        ))
}
fn rotation(ui: &mut Ui, r: &mut Option<u16>) {
    ComboBox::from_id_salt("rotation")
        .selected_text(r.map_or("Auto".into(), |v| format!("{v}°")))
        .show_ui(ui, |ui| {
            ui.selectable_value(r, None, "Auto");
            for v in [0, 90, 180, 270] {
                ui.selectable_value(r, Some(v), format!("{v}°"));
            }
        });
}
fn label(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
fn toggle(ui: &mut Ui, on: &mut bool) {
    let (rect, res) = ui.allocate_exact_size(vec2(40., 22.), Sense::click());
    if res.clicked() {
        *on = !*on
    }
    ui.painter()
        .rect_filled(rect, 11., if *on { BLUE } else { Color32::GRAY });
    ui.painter().circle_filled(
        pos2(rect.left() + if *on { 29. } else { 11. }, rect.center().y),
        8.,
        Color32::WHITE,
    );
}
fn show_img(ui: &mut Ui, t: Option<&TextureHandle>, size: Vec2, mode: &Fit, scale: u8) -> Response {
    let (r, res) = ui.allocate_exact_size(size, Sense::click());
    ui.painter().rect_filled(r, 7., Color32::from_gray(18));
    if let Some(t) = t {
        let ratio = t.aspect_ratio() / r.aspect_ratio();
        let mut uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        let mut dest = r;
        match mode {
            Fit::Fill => {
                uv = Rect::from_center_size(
                    pos2(0.5, 0.5),
                    vec2((1. / ratio).min(1.), ratio.min(1.)),
                )
            }
            Fit::Contain => {
                dest = Rect::from_center_size(
                    r.center(),
                    vec2(size.x * ratio.min(1.), size.y * (1. / ratio).min(1.)),
                )
            }
            _ => {}
        }
        dest = Rect::from_center_size(
            dest.center(),
            dest.size() * (scale.clamp(25, 100) as f32 / 100.),
        );
        eg::Image::new(t).uv(uv).corner_radius(7).paint_at(ui, dest);
    } else {
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            "Drop wallpaper here",
            FontId::proportional(15.),
            Color32::LIGHT_GRAY,
        );
    }
    res
}
impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;
        let path = directories::ProjectDirs::from("", "", "RustyPanel")
            .unwrap()
            .config_dir()
            .join("settings.json");
        let mut msg = String::new();
        let cfg: Settings = fs::read(&path)
            .ok()
            .and_then(|v| Settings::load(&v).ok())
            .filter(|s| {
                s.panels.len() >= 2
                    && s.panels
                        .iter()
                        .skip(2)
                        .all(|d| d.profile.validate().is_ok())
            })
            .unwrap_or_else(|| {
                if path.exists() {
                    msg = "Invalid settings. Using defaults.".into();
                    let _ = fs::copy(&path, path.with_extension("backup"));
                }
                Settings::default()
            });
        let (sender, rx) = mpsc::channel::<PathBuf>();
        let (tx, results) = mpsc::channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            while let Ok(path) = rx.recv() {
                let img = media::preview(&path);
                if tx.send((path, img)).is_err() {
                    break;
                }
                c.request_repaint()
            }
        });
        #[cfg(windows)]
        let tray = shell::tray(cc).map_err(|e| msg = e.to_string()).ok();
        let mut a = Self {
            cfg,
            path,
            msg,
            page: 0,
            workers: vec![],
            draft: Draft::default(),
            selected: 0,
            sender,
            results,
            thumbs: HashMap::new(),
            logo: texture(ctx, &image::load_from_memory(ICON).unwrap()),
            first: true,
            #[cfg(windows)]
            tray,
        };
        a.restart();
        a
    }
    fn restart(&mut self) {
        let mut old = std::mem::take(&mut self.workers);
        let excluded: Vec<_> = self
            .cfg
            .panels
            .iter()
            .filter_map(|d| d.profile.pid.map(|id| (d.profile.vid, id)))
            .collect();
        for d in &self.cfg.panels {
            let existing = old.iter().position(|w| {
                w.display.profile == d.profile
                    && w.display.enabled == d.enabled
                    && (d.profile.pid.is_some() || w.excluded == excluded)
            });
            if let Some(i) = existing {
                let mut worker = old.swap_remove(i);
                if worker.display == *d || worker.control.send(Some(d.clone())).is_ok() {
                    worker.display = d.clone();
                    self.workers.push(worker);
                    continue;
                }
            }
            {
                if let Some(i) = old.iter().position(|w| {
                    w.display.profile.vid == d.profile.vid && w.display.profile.pid == d.profile.pid
                }) {
                    drop(old.swap_remove(i));
                }
                self.workers
                    .push(Worker::start(d.clone(), false, excluded.clone()))
            }
        }
    }
    fn save(&mut self) -> anyhow::Result<()> {
        let dir = self.path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut tmp, &self.cfg)?;
        tmp.persist(&self.path)?;
        Ok(())
    }
    fn thumb(&mut self, path: &Path) -> Option<TextureHandle> {
        if !self.thumbs.contains_key(path) {
            let _ = self.sender.send(path.into());
            self.thumbs.insert(path.into(), None);
        }
        self.thumbs[path].clone()
    }
    fn add(&mut self, path: PathBuf, target: Option<usize>) {
        self.cfg.files.retain(|p| *p != path);
        self.cfg.files.insert(0, path.clone());
        self.thumbs.remove(&path);
        if let Some(i) = target {
            self.cfg.panels[i].file = Some(path);
            self.cfg.panels[i].enabled = true;
        }
    }
    fn choose(&mut self, target: Option<usize>) {
        #[cfg(windows)]
        {
            let dialog = rfd::FileDialog::new().add_filter(
                "Wallpapers",
                &[
                    "png", "bmp", "jpg", "jpeg", "gif", "tif", "tiff", "ico", "webp", "zt", "mp4",
                    "mkv", "mov", "webm", "avi", "wmv", "avif", "heic",
                ],
            );
            if target.is_some() {
                if let Some(p) = dialog.pick_file() {
                    self.add(p, target)
                }
            } else if let Some(ps) = dialog.pick_files() {
                for p in ps {
                    self.add(p, None)
                }
            }
        }
    }
    fn wizard(&mut self, profile: Option<Profile>, edit: Option<usize>) {
        let p = profile.unwrap_or_else(|| {
            let mut p = Profile::builtins().remove(0);
            p.name.clear();
            p
        });
        self.page = 2;
        self.draft = Draft {
            vid: format!("{:04X}", p.vid),
            pid: p.pid.map_or(String::new(), |v| format!("{v:04X}")),
            profile: Some(p),
            edit,
            ..Default::default()
        };
        #[cfg(windows)]
        {
            self.draft.devices = device::devices();
        }
    }
    fn cancel(&mut self) {
        let running = self.draft.test.is_some();
        self.draft = Draft::default();
        if running {
            self.restart()
        }
    }
    fn displays(&mut self, ui: &mut Ui, drops: &mut Vec<PathBuf>) {
        ui.horizontal(|ui| {
            ui.heading("Displays");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("+  Add LCD").clicked() {
                    self.wizard(None, None)
                }
            });
        });
        ui.add_space(10.);
        for i in 0..self.cfg.panels.len() {
            let mut d = self.cfg.panels[i].clone();
            let s = self.workers[i].text();
            let detected = *self.workers[i].resolution.lock().unwrap();
            let (width, height) = detected.unwrap_or((d.profile.width, d.profile.height));
            let t = d.file.as_ref().and_then(|p| self.thumb(p));
            let mut pick = false;
            let response = ui
                .push_id(i, |ui| {
                    card(ui).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (dot, _) = ui.allocate_exact_size(vec2(10., 10.), Sense::hover());
                            ui.painter().circle_filled(
                                dot.center(),
                                5.,
                                if s.starts_with("Connected") || s == "Playing" {
                                    Color32::LIGHT_GREEN
                                } else {
                                    Color32::GRAY
                                },
                            );
                            ui.label(RichText::new(&d.profile.name).size(18.).strong());
                            ui.weak(if detected.is_none() && d.profile.pid.is_none() {
                                "  Auto".into()
                            } else {
                                format!("  {width} × {height}")
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                toggle(ui, &mut d.enabled);
                                ui.add(Label::new(&s).truncate()).on_hover_text(&s);
                            });
                        });
                        ui.add_space(6.);
                        ui.separator();
                        ui.add_space(5.);
                        ui.horizontal(|ui| {
                            let w = ui.available_width() - 228.;
                            let ar = width as f32 / height as f32;
                            let size = vec2(w.min(190. * ar), (w / ar).min(190.));
                            ui.allocate_ui_with_layout(
                                vec2(w, size.y.max(128.)),
                                Layout::centered_and_justified(Direction::LeftToRight),
                                |ui| {
                                    pick =
                                        show_img(ui, t.as_ref(), size, &d.fit, d.scale).clicked();
                                },
                            );
                            ui.vertical(|ui| {
                                ui.set_width(212.);
                                ui.add(
                                    Label::new(
                                        RichText::new(
                                            d.file
                                                .as_deref()
                                                .map(label)
                                                .unwrap_or("No wallpaper".into()),
                                        )
                                        .strong()
                                        .size(16.),
                                    )
                                    .truncate(),
                                );
                                pick |= primary(ui, "Change wallpaper").clicked();
                                Grid::new("options").min_col_width(76.).show(ui, |ui| {
                                    ui.label("Fit");
                                    ComboBox::from_id_salt("fit")
                                        .selected_text(format!("{:?}", d.fit))
                                        .show_ui(ui, |ui| {
                                            for m in [Fit::Fill, Fit::Contain, Fit::Stretch] {
                                                ui.selectable_value(
                                                    &mut d.fit,
                                                    m.clone(),
                                                    format!("{m:?}"),
                                                );
                                            }
                                        });
                                    ui.end_row();
                                    ui.label(format!("Size {}%", d.scale));
                                    ui.add(
                                        Slider::new(&mut d.scale, 25..=100)
                                            .suffix("%")
                                            .show_value(false),
                                    )
                                    .on_hover_text(format!("{}%", d.scale));
                                    ui.end_row();
                                    ui.label("Rotation");
                                    rotation(ui, &mut d.profile.rotation);
                                    ui.end_row();
                                    ui.label("CPU usage");
                                    toggle(ui, &mut d.stats);
                                    ui.end_row();
                                });
                            });
                        });
                    })
                })
                .inner
                .response;
            self.cfg.panels[i] = d;
            if pick {
                self.choose(Some(i))
            }
            if ui
                .ctx()
                .pointer_hover_pos()
                .is_some_and(|pt| response.rect.contains(pt))
            {
                if let Some(p) = drops.pop() {
                    self.add(p, Some(i))
                }
            }
            ui.add_space(9.);
        }
        ui.horizontal(|ui| {
            ui.strong("Recent wallpapers");
            if ui.link("View library").clicked() {
                self.page = 1
            }
        });
        if self.cfg.files.is_empty() {
            ui.weak("Drop a picture, GIF, video or .zt theme onto a display.");
        }
        self.gallery(ui, true);
    }
    fn gallery(&mut self, ui: &mut Ui, recent: bool) {
        if !recent {
            ui.heading("Library");
            ui.horizontal(|ui| {
                if primary(ui, "Import files").clicked() {
                    self.choose(None)
                }
                ui.label("Apply to");
                ComboBox::from_id_salt("target")
                    .selected_text(&self.cfg.panels[self.selected].profile.name)
                    .show_ui(ui, |ui| {
                        for (i, d) in self.cfg.panels.iter().enumerate() {
                            ui.selectable_value(&mut self.selected, i, &d.profile.name);
                        }
                    });
            });
            ui.label("Choose a wallpaper to apply it to the selected LCD. Removing a shortcut keeps the original file.");
        }
        let width = (ui.available_width() - 50.) / 5.;
        let files = self.cfg.files.clone();
        ui.horizontal_wrapped(|ui| {
            for path in files.iter().take(if recent { 5 } else { files.len() }) {
                let t = self.thumb(path);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    if show_img(ui, t.as_ref(), vec2(width, width * 0.58), &Fit::Fill, 100)
                        .on_hover_text(path.display().to_string())
                        .clicked()
                    {
                        if recent {
                            self.page = 1
                        } else {
                            // Reuse the existing thumbnail. Dropping it here used to re-decode the GIF during a switch.
                            self.cfg.panels[self.selected].file = Some(path.clone());
                            self.cfg.panels[self.selected].enabled = true;
                            self.cfg.files.retain(|p| p != path);
                            self.cfg.files.insert(0, path.clone());
                            self.page = 0
                        }
                    }
                    if !recent {
                        ui.horizontal(|ui| {
                            if ui.small_button("×").clicked() {
                                self.cfg.files.retain(|p| p != path);
                                self.thumbs.remove(path);
                            }
                            ui.add(Label::new(label(path)).truncate());
                        });
                    }
                });
            }
        });
    }

    fn models(&mut self, ui: &mut Ui) {
        if self.draft.profile.is_none() {
            ui.heading("LCD models");
            ui.horizontal(|ui| {
                if primary(ui, "+  Add LCD").clicked() {
                    self.wizard(None, None)
                }
                #[cfg(windows)]
                if ui.button("Import profile").clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("Profile", &["json"])
                        .pick_file()
                    {
                        let read = || -> anyhow::Result<Profile> {
                            let v: Profile = serde_json::from_slice(&fs::read(p)?)?;
                            v.validate()?;
                            Ok(v)
                        };
                        match read() {
                            Ok(p) => self.wizard(Some(p), None),
                            Err(e) => self.msg = e.to_string(),
                        }
                    }
                }
            });
            ui.label(
                "Profiles share a USB protocol. Use an exact product ID for each additional model.",
            );
            for (i, d) in self.cfg.panels.clone().iter().enumerate() {
                let p = &d.profile;
                let mut remove = false;
                card(ui).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.strong(&p.name);
                    ui.label(format!(
                        "{:?}   ·   {:04X}:{}   ·   {}",
                        p.protocol,
                        p.vid,
                        p.pid.map_or("auto".into(), |v| format!("{v:04X}")),
                        if p.pid.is_none() {
                            "Automatic resolution".into()
                        } else {
                            format!("{} × {}", p.width, p.height)
                        }
                    ));
                    ui.horizontal(|ui| {
                        if i < 2 {
                            ui.weak("Built in");
                        } else {
                            if ui.button("Edit").clicked() {
                                self.wizard(Some(p.clone()), Some(i))
                            }
                            if ui.button("Remove").clicked() {
                                remove = true
                            }
                        }
                        if ui.button("Duplicate").clicked() {
                            let mut copy = p.clone();
                            copy.pid = None;
                            copy.name.push_str(" copy");
                            self.wizard(Some(copy), None)
                        }
                        #[cfg(windows)]
                        if p.pid.is_some() && ui.button("Export JSON").clicked() {
                            if let Some(path) = rfd::FileDialog::new()
                                .set_file_name("profile.json")
                                .save_file()
                            {
                                if let Err(e) =
                                    fs::write(path, serde_json::to_vec_pretty(p).unwrap())
                                {
                                    self.msg = e.to_string()
                                }
                            }
                        }
                    });
                });
                if remove {
                    self.cfg.panels.remove(i);
                    self.selected = 0;
                    break;
                }
            }
            return;
        }
        ui.heading("Add LCD model");
        ui.label("Create a profile for a screen that uses a supported protocol.");
        ui.add_space(14.);
        let d = &mut self.draft;
        ui.horizontal(|ui| {
            for (i, name) in ["1   Device", "2   Profile", "3   Test"].iter().enumerate() {
                ui.add_space(20.);
                ui.label(RichText::new(*name).size(17.).color(if i == d.step {
                    ui.visuals().hyperlink_color
                } else {
                    ui.visuals().weak_text_color()
                }));
            }
        });
        ui.add_space(16.);
        let p = d.profile.as_mut().unwrap();
        let mut save = false;
        let mut cancel = false;
        let mut back = false;
        card(ui).show(ui,|ui|{
 ui.set_width(ui.available_width());
 match d.step{
 0=>{
 ui.strong("USB device");
 ui.label("Select only your LCD. Check its vendor and product IDs in Device Manager.");
 ComboBox::from_id_salt("usb").selected_text(format!("{}:{}",d.vid,d.pid)).show_ui(ui,|ui|{for(v,id)in &d.devices{
 if ui.button(format!("{v:04X}:{id:04X}")).clicked(){d.vid=format!("{v:04X}");d.pid=format!("{id:04X}")}
 }});
 ui.horizontal(|ui|{ui.label("Vendor ID");ui.add(TextEdit::singleline(&mut d.vid).desired_width(80.));ui.label("Product ID");ui.add(TextEdit::singleline(&mut d.pid).desired_width(80.));});
 ui.weak("Enter four hexadecimal digits per field.");
 if primary(ui,"Next").clicked(){
 if let (Ok(v),Ok(id))=(u16::from_str_radix(&d.vid,16),u16::from_str_radix(&d.pid,16)){
 if d.vid.len()!=4||d.pid.len()!=4||v==0||self.cfg.panels.iter().enumerate().any(|(i,a)|Some(i)!=d.edit&&a.profile.vid==v&&a.profile.pid==Some(id)){self.msg="Invalid vendor or duplicate LCD ID".into()}
 else{p.vid=v;p.pid=Some(id);d.step=1}
 }else{self.msg="Enter valid hexadecimal IDs".into()}
 }}
 1=>{
 Grid::new("profile").spacing([36.,20.]).show(ui,|ui|{
 ui.label("Model name");ui.text_edit_singleline(&mut p.name);ui.end_row();
 ui.label("Protocol");ComboBox::from_id_salt("proto").selected_text(format!("{:?}",p.protocol)).show_ui(ui,|ui|{ui.selectable_value(&mut p.protocol,Protocol::LovingCool,"LOVINGCOOL · USB serial");ui.selectable_value(&mut p.protocol,Protocol::Thermalright,"Thermalright · WinUSB");});ui.end_row();
 ui.label("Resolution");ui.horizontal(|ui|{ui.add(DragValue::new(&mut p.width).range(64..=4096));ui.label("×");ui.add(DragValue::new(&mut p.height).range(64..=4096));ui.label("px");});ui.end_row();
 ui.label("Rotation");rotation(ui,&mut p.rotation);ui.end_row();});
 ui.add_space(14.);if primary(ui,"Next").clicked(){match p.validate(){Ok(())=>d.step=2,Err(e)=>self.msg=e.to_string()}}
 }
 _=>{
 ui.strong(format!("{}   ·   {:04X}:{:04X}",p.name,p.vid,p.pid.unwrap()));
 ui.label("Test pauses playback and sends color bars to this device. Only continue if the LCD supports the selected protocol.");
 if d.test.is_none(){if primary(ui,"Send test pattern").clicked(){self.workers.clear();d.test=Some(Worker::start(p.clone().into(),true,vec![]));}}
 else{let s=d.test.as_ref().unwrap().text();ui.add(Label::new(&s).truncate()).on_hover_text(&s);if s=="Test pattern sent"&&primary(ui,"Looks correct · Save").clicked(){save=true}}
 }
 }
 });
        ui.horizontal(|ui| {
            if d.step > 0 && ui.button("Back").clicked() {
                back = true
            }
            if ui.button("Cancel").clicked() {
                cancel = true
            }
        });
        if save {
            if let Some(i) = d.edit {
                self.cfg.panels[i].profile = p.clone()
            } else {
                self.cfg.panels.push(p.clone().into())
            }
            self.selected = d.edit.unwrap_or(self.cfg.panels.len() - 1);
            self.draft = Draft::default();
            self.msg.clear();
            self.page = 0;
        } else if cancel {
            self.cancel()
        } else if back {
            d.step -= 1;
            if d.test.take().is_some() {
                self.restart()
            }
        }
    }
    fn settings(&mut self, ui: &mut Ui) {
        ui.heading("Settings");
        card(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.strong("Appearance");
            ui.horizontal(|ui| {
                for name in ["System", "Light", "Dark"] {
                    ui.selectable_value(&mut self.cfg.theme, name.into(), name);
                }
            });
            ui.separator();
            ui.strong("Windows");
            ui.checkbox(&mut self.cfg.tray, "Close to system tray");
            if ui
                .checkbox(&mut self.cfg.startup, "Start with Windows")
                .changed()
            {
                #[cfg(windows)]
                if let Err(e) = shell::startup(self.cfg.startup) {
                    self.cfg.startup = !self.cfg.startup;
                    self.msg = e.to_string()
                }
            }
            ui.separator();
            ui.label("Video, HEIC and AVIF require FFmpeg beside RustyPanel or on PATH.");
            ui.weak(self.path.display().to_string());
            ui.label(concat!(
                "RustyPanel ",
                env!("CARGO_PKG_VERSION"),
                "   ·   GPLv3"
            ));
        });
    }
}
impl Drop for App {
    fn drop(&mut self) {
        let mut workers = std::mem::take(&mut self.workers);
        workers.extend(self.draft.test.take());
        for w in &workers {
            let _ = w.control.send(None);
        }
        let deadline = std::time::Instant::now() + Duration::from_millis(1500);
        while std::time::Instant::now() < deadline
            && workers
                .iter()
                .any(|w| w.handle.as_ref().is_some_and(|h| !h.is_finished()))
        {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        #[cfg(windows)]
        {
            if shell::EXIT.load(std::sync::atomic::Ordering::Acquire) {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            if self.tray.is_some() {
                if self.first
                    && ctx.cumulative_pass_nr() > 0
                    && std::env::args().any(|a| a == "--tray")
                {
                    ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                }
                if self.cfg.tray && ctx.input(|i| i.viewport().close_requested()) {
                    ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                    ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                }
            }
        }
        if ctx.cumulative_pass_nr() > 0 {
            self.first = false;
        }
        ctx.set_theme(match self.cfg.theme.as_str() {
            "Light" => ThemePreference::Light,
            "Dark" => ThemePreference::Dark,
            _ => ThemePreference::System,
        });
        ctx.style_mut(|s| {
            s.spacing.item_spacing = vec2(9., 8.);
            s.spacing.button_padding = vec2(12., 6.);
            s.spacing.interact_size.y = 26.;
            s.text_styles
                .insert(TextStyle::Body, FontId::proportional(15.));
            s.text_styles
                .insert(TextStyle::Button, FontId::proportional(15.));
            s.text_styles
                .insert(TextStyle::Heading, FontId::proportional(26.));
            if s.visuals.dark_mode {
                s.visuals.panel_fill = Color32::from_gray(27);
                s.visuals.hyperlink_color = BLUE;
                s.visuals.override_text_color = Some(Color32::from_gray(237));
            }
        });
        while let Ok((path, result)) = self.results.try_recv() {
            match result {
                Ok(im) => {
                    self.thumbs.insert(path, Some(texture(ctx, &im)));
                }
                Err(e) => self.msg = format!("{} · {e}", label(&path)),
            }
        }
        let before = self.cfg.clone();
        let mut drops: Vec<_> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        SidePanel::left("sidebar")
            .exact_width(185.)
            .resizable(false)
            .frame(
                Frame::new()
                    .inner_margin(12)
                    .fill(if ctx.style().visuals.dark_mode {
                        Color32::from_gray(33)
                    } else {
                        Color32::from_gray(238)
                    }),
            )
            .show(ctx, |ui| {
                ui.add_space(6.);
                ui.horizontal(|ui| {
                    ui.add(Image::new(&self.logo).fit_to_exact_size(vec2(32., 32.)));
                    ui.label(RichText::new("rustypanel").strong().size(21.));
                });
                ui.add_space(24.);
                for (i, n) in ["Displays", "Library", "LCD models", "Settings"]
                    .iter()
                    .enumerate()
                {
                    let active = i == self.page;
                    let (rct, r) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::click());
                    let paint = ui.painter();
                    let fg = ui.visuals().text_color();
                    if active || r.hovered() {
                        paint.rect_filled(
                            rct,
                            7.,
                            if active {
                                ui.visuals().widgets.active.bg_fill
                            } else {
                                ui.visuals().widgets.hovered.bg_fill
                            },
                        );
                    }
                    let center = pos2(rct.left() + 25., rct.center().y);
                    let pen = Stroke::new(1.6, fg);
                    let line = |a, b| {
                        paint.line_segment([center + a, center + b], pen);
                    };
                    let box_at = |w, h| {
                        paint.rect_stroke(
                            Rect::from_center_size(center, vec2(w, h)),
                            2.,
                            pen,
                            StrokeKind::Middle,
                        );
                    };
                    match i {
                        0 => {
                            box_at(18., 12.);
                            line(vec2(0., 6.), vec2(0., 9.));
                            line(vec2(-5., 9.), vec2(5., 9.));
                        }
                        1 => {
                            for dx in [-7., -3., 1., 6.] {
                                line(vec2(dx, -8.), vec2(if dx == 6. { 9. } else { dx }, 8.));
                            }
                        }
                        2 => {
                            box_at(12., 12.);
                            box_at(5., 5.);
                            for a in [-3., 3.] {
                                for b in [-1., 1.] {
                                    line(vec2(a, b * 6.), vec2(a, b * 9.));
                                    line(vec2(b * 6., a), vec2(b * 9., a));
                                }
                            }
                        }
                        _ => {
                            paint.text(
                                center,
                                Align2::CENTER_CENTER,
                                "⚙",
                                FontId::proportional(21.),
                                fg,
                            );
                        }
                    }
                    paint.text(
                        center + vec2(21., 0.),
                        Align2::LEFT_CENTER,
                        *n,
                        FontId::proportional(16.),
                        fg,
                    );
                    if active {
                        ui.painter().rect_filled(
                            Rect::from_min_size(r.rect.min + vec2(1., 8.), vec2(4., 26.)),
                            2.,
                            BLUE,
                        );
                    }
                    if r.clicked() {
                        self.cancel();
                        self.page = i
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    let n = self
                        .workers
                        .iter()
                        .filter(|w| {
                            matches!(
                                w.text().as_str(),
                                "Playing" | "Connected · choose wallpaper"
                            )
                        })
                        .count();
                    ui.label(format!("{n} connected"));
                });
            });
        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(22),
            )
            .show(ctx, |ui| {
                if !self.msg.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("×").clicked() {
                            self.msg.clear()
                        }
                        ui.colored_label(
                            if ui.visuals().dark_mode {
                                Color32::LIGHT_RED
                            } else {
                                Color32::DARK_RED
                            },
                            &self.msg,
                        );
                    });
                }
                ScrollArea::vertical()
                    .id_salt(self.page)
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.page {
                        0 => self.displays(ui, &mut drops),
                        1 => self.gallery(ui, false),
                        2 => self.models(ui),
                        _ => self.settings(ui),
                    });
            });
        for path in drops {
            self.add(path, None)
        }
        if self.workers.is_empty() && self.draft.test.is_none() {
            self.restart()
        }
        if before != self.cfg {
            if before.panels != self.cfg.panels && self.draft.test.is_none() {
                self.restart()
            }
            if let Err(e) = self.save() {
                self.msg = e.to_string()
            }
        }
        ctx.request_repaint_after(Duration::from_millis(750));
    }
}
