//! `test-cam`: a live camera viewer with every control the camera exposes.
//!
//! For setting up a camera for `optic-cam`: aim and focus it (a focus score
//! with a best-so-far mark helps), set exposure against the histogram and
//! the clipped/crushed fractions, then copy the `optic-cam --control` flags
//! that reproduce the settings. Controls are applied live; they persist in
//! the camera after the viewer closes, until the camera is reset or
//! unplugged ("Restore" puts back what it had when the viewer opened it).
//!
//! usage: test-cam [--device /dev/videoN]

mod camera;
mod controls;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use camera::{Capture, DeviceInfo, FrameStats, Mode};
use controls::{Ctl, Kind};
use eframe::egui;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let device = match args.as_slice() {
        [] => None,
        [flag, path] if flag == "--device" => Some(PathBuf::from(path)),
        _ => {
            eprintln!("usage: test-cam [--device /dev/videoN]");
            std::process::exit(2);
        }
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 880.0])
            .with_title("test-cam"),
        ..Default::default()
    };
    eframe::run_native(
        "test-cam",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc.egui_ctx.clone(), device)))),
    )
}

struct App {
    ctx: egui::Context,
    devices: Vec<DeviceInfo>,
    device: usize,
    modes: Vec<Mode>,
    mode: usize,
    fps: Option<u32>,
    capture: Option<Capture>,
    control_dev: Option<v4l::Device>,
    controls: Vec<Ctl>,
    last_refresh: Instant,
    last_touch: Instant,
    texture: Option<egui::TextureHandle>,
    stats: FrameStats,
    frame_size: [usize; 2],
    best_focus: f32,
    message: Option<String>,
    /// Show the image mirrored left to right (display only).
    mirror: bool,
}

impl App {
    fn new(ctx: egui::Context, wanted: Option<PathBuf>) -> Self {
        let devices = camera::devices();
        let device = wanted
            .and_then(|w| devices.iter().position(|d| d.path == w))
            .unwrap_or(0);
        let mut app = Self {
            ctx,
            devices,
            device,
            modes: Vec::new(),
            mode: 0,
            fps: None,
            capture: None,
            control_dev: None,
            controls: Vec::new(),
            last_refresh: Instant::now(),
            last_touch: Instant::now() - Duration::from_secs(10),
            texture: None,
            stats: FrameStats::default(),
            frame_size: [0, 0],
            best_focus: 0.0,
            message: None,
            mirror: false,
        };
        app.open_device();
        app
    }

    fn path(&self) -> Option<PathBuf> {
        self.devices.get(self.device).map(|d| d.path.clone())
    }

    /// Load the current device's modes and controls, pick a mode, start.
    fn open_device(&mut self) {
        self.capture = None;
        self.message = None;
        let Some(path) = self.path() else {
            self.message = Some("no capture devices found".into());
            return;
        };
        self.modes = camera::modes(&path).unwrap_or_default();
        // The largest mode that still runs at 25 fps or more, else the largest.
        self.mode = self
            .modes
            .iter()
            .position(|m| m.fps.first().is_some_and(|&f| f >= 25))
            .unwrap_or(0);
        self.fps = self
            .modes
            .get(self.mode)
            .and_then(|m| m.fps.first().copied());
        self.control_dev = controls::open(&path).ok();
        self.controls = self
            .control_dev
            .as_ref()
            .and_then(|d| controls::query(d).ok())
            .unwrap_or_default();
        self.best_focus = 0.0;
        self.restart();
    }

    fn restart(&mut self) {
        self.capture = None; // stop the old one first: a camera streams to one reader
        let (Some(path), Some(mode)) = (self.path(), self.modes.get(self.mode).cloned()) else {
            self.message =
                Some("this camera offers no mode the viewer can decode (MJPEG, YUYV, GREY)".into());
            return;
        };
        let ctx = self.ctx.clone();
        self.capture = Some(Capture::start(path, mode, self.fps, move || {
            ctx.request_repaint()
        }));
        self.best_focus = 0.0;
    }

    /// Re-read values and active/inactive flags (auto modes change them).
    fn refresh_controls(&mut self) {
        let Some(dev) = &self.control_dev else { return };
        if let Ok(fresh) = controls::query(dev) {
            for c in &mut self.controls {
                if let Some(f) = fresh.iter().find(|f| f.id == c.id) {
                    c.value = f.value;
                    c.inactive = f.inactive;
                }
            }
        }
        self.last_refresh = Instant::now();
    }

    fn set(&mut self, i: usize, value: i64) {
        let Some(dev) = &self.control_dev else { return };
        match controls::set(dev, &self.controls[i], value) {
            Ok(()) => {
                self.controls[i].value = value;
                self.message = None;
            }
            Err(e) => self.message = Some(format!("{}: {e}", self.controls[i].name)),
        }
        self.last_touch = Instant::now();
    }

    fn take_frame(&mut self) {
        let Some(cap) = &self.capture else { return };
        let frame = cap.shared.lock().unwrap().latest.take();
        if let Some(f) = frame {
            let image = egui::ColorImage::from_rgb([f.width, f.height], &f.rgb);
            match &mut self.texture {
                Some(t) => t.set(image, egui::TextureOptions::LINEAR),
                None => {
                    self.texture = Some(self.ctx.load_texture(
                        "camera",
                        image,
                        egui::TextureOptions::LINEAR,
                    ))
                }
            }
            self.frame_size = [f.width, f.height];
            self.best_focus = self.best_focus.max(f.stats.focus);
            self.stats = f.stats;
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let before = (self.device, self.mode, self.fps);
            let current = self
                .devices
                .get(self.device)
                .map_or("none".to_string(), |d| {
                    format!("{} ({})", d.path.display(), d.name)
                });
            egui::ComboBox::from_id_salt("device")
                .selected_text(current)
                .width(300.0)
                .show_ui(ui, |ui| {
                    for (i, d) in self.devices.iter().enumerate() {
                        ui.selectable_value(
                            &mut self.device,
                            i,
                            format!("{} ({})", d.path.display(), d.name),
                        );
                    }
                });
            if ui
                .button("⟳")
                .on_hover_text("Look for cameras again")
                .clicked()
            {
                let path = self.path();
                self.devices = camera::devices();
                self.device = path
                    .and_then(|p| self.devices.iter().position(|d| d.path == p))
                    .unwrap_or(0);
            }
            let mode_label = self
                .modes
                .get(self.mode)
                .map_or("-".to_string(), Mode::label);
            egui::ComboBox::from_id_salt("mode")
                .selected_text(mode_label)
                .show_ui(ui, |ui| {
                    for (i, m) in self.modes.iter().enumerate() {
                        let fps = m
                            .fps
                            .first()
                            .map_or(String::new(), |f| format!(" (up to {f} fps)"));
                        ui.selectable_value(&mut self.mode, i, format!("{}{fps}", m.label()));
                    }
                });
            let rates = self
                .modes
                .get(self.mode)
                .map(|m| m.fps.clone())
                .unwrap_or_default();
            egui::ComboBox::from_id_salt("fps")
                .selected_text(
                    self.fps
                        .map_or("default".to_string(), |f| format!("{f} fps")),
                )
                .show_ui(ui, |ui| {
                    for f in rates {
                        ui.selectable_value(&mut self.fps, Some(f), format!("{f} fps"));
                    }
                });
            if let Some(cap) = &self.capture {
                let s = cap.shared.lock().unwrap();
                if let Some(n) = &s.negotiated {
                    ui.label(format!("got {n} · {:.1} fps delivered", s.fps));
                }
            }
            if (self.device, self.mode, self.fps) != before {
                if self.device != before.0 {
                    self.open_device();
                } else {
                    if self.mode != before.1 {
                        self.fps = self
                            .modes
                            .get(self.mode)
                            .and_then(|m| m.fps.first().copied());
                    }
                    self.restart();
                }
            }
        });
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading("Image");
            ui.checkbox(&mut self.mirror, "Mirror left–right")
                .on_hover_text("Flip the picture as shown here, like a mirror. Display only: optic-cam always reads the camera's own orientation, which a QR code needs.");
            let s = &self.stats;
            ui.label(format!("{}×{} · mean level {:.0}", self.frame_size[0], self.frame_size[1], s.mean));
            ui.label(format!("clipped (≥250) {:.1}% · crushed (≤5) {:.1}%", s.clipped * 100.0, s.crushed * 100.0));
            histogram(ui, &s.histogram);
            ui.horizontal(|ui| {
                ui.label(format!("focus {:.1}", s.focus));
                let frac = if self.best_focus > 0.0 { s.focus / self.best_focus } else { 0.0 };
                ui.add(egui::ProgressBar::new(frac).desired_width(140.0).text(format!("{:.0}% of best", frac * 100.0)));
                if ui.small_button("reset").on_hover_text("Forget the best focus seen").clicked() {
                    self.best_focus = 0.0;
                }
            })
            .response
            .on_hover_text("Sharpness of the centre half of the image. Turn the focus ring for the highest value; the bar shows it against the best seen.");

            ui.separator();
            ui.heading("Controls");
            ui.horizontal(|ui| {
                if ui.button("Defaults").on_hover_text("Set every control to the driver's default").clicked() {
                    for i in 0..self.controls.len() {
                        let c = &self.controls[i];
                        if !c.read_only && !matches!(c.kind, Kind::Button) && c.value != c.default {
                            self.set(i, self.controls[i].default);
                        }
                    }
                }
                if ui.button("Restore").on_hover_text("Put back the values the camera had when the viewer opened it").clicked() {
                    for i in 0..self.controls.len() {
                        let c = &self.controls[i];
                        if !c.read_only && !matches!(c.kind, Kind::Button) && c.value != c.initial {
                            self.set(i, self.controls[i].initial);
                        }
                    }
                }
            });
            if self.controls.is_empty() {
                ui.label("This camera reports no controls.");
            }
            for i in 0..self.controls.len() {
                let c = self.controls[i].clone();
                let enabled = !c.read_only && !c.inactive;
                ui.add_enabled_ui(enabled, |ui| {
                    ui.horizontal(|ui| {
                        let mut v = c.value;
                        let changed = match &c.kind {
                            Kind::Int { min, max, step } => {
                                let mut slider = egui::Slider::new(&mut v, *min..=*max).step_by(*step as f64).text(&c.name);
                                if *min >= 0 && *max >= 1000 && *max / (*min).max(1) >= 100 {
                                    slider = slider.logarithmic(true);
                                }
                                ui.add(slider).changed()
                            }
                            Kind::Bool => {
                                let mut b = v != 0;
                                let r = ui.checkbox(&mut b, &c.name).changed();
                                v = i64::from(b);
                                r
                            }
                            Kind::Menu(items) => {
                                let label = items.iter().find(|(k, _)| *k == v).map_or(v.to_string(), |(_, n)| n.clone());
                                let mut r = false;
                                egui::ComboBox::from_id_salt(c.id).selected_text(label).show_ui(ui, |ui| {
                                    for (k, n) in items {
                                        r |= ui.selectable_value(&mut v, *k, n).changed();
                                    }
                                });
                                ui.label(&c.name);
                                r
                            }
                            Kind::Button => ui.button(&c.name).clicked(),
                        };
                        if changed {
                            self.set(i, v);
                        }
                        if !matches!(c.kind, Kind::Button) && c.value != c.default && ui.small_button("↺").on_hover_text(format!("default: {}", c.default)).clicked() {
                            self.set(i, c.default);
                        }
                    });
                })
                .response
                .on_disabled_hover_text(if c.read_only { "read-only" } else { "inactive: another control (an auto mode) is in charge of it" });
            }

            ui.separator();
            ui.heading("For optic-cam");
            let mut flags = String::new();
            if let (Some(d), Some(m)) = (self.devices.get(self.device), self.modes.get(self.mode)) {
                flags = format!("--device {} --width {} --height {}", d.path.display(), m.width, m.height);
                if &m.fourcc.repr == b"YUYV" {
                    flags.push_str(" --format yuyv");
                }
                if let Some(f) = self.fps {
                    flags.push_str(&format!(" --fps {f}"));
                }
            }
            let ctl_flags = controls::optic_cam_flags(&self.controls);
            if !ctl_flags.is_empty() {
                flags = format!("{flags} {ctl_flags}");
            }
            ui.add(egui::Label::new(egui::RichText::new(&flags).monospace()).wrap());
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(flags);
            }
        });
    }
}

/// A 64-bin luminance histogram, with the clipped and crushed ends in red.
fn histogram(ui: &mut egui::Ui, bins: &[u32]) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().min(320.0), 70.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, egui::Color32::from_gray(24));
    let max = bins.iter().copied().max().unwrap_or(0).max(1) as f32;
    let w = rect.width() / bins.len().max(1) as f32;
    for (i, &b) in bins.iter().enumerate() {
        let h = (b as f32 / max).sqrt() * (rect.height() - 2.0); // sqrt keeps small bins visible
        let x = rect.left() + i as f32 * w;
        let color = if i == 0 || i + 1 == bins.len() {
            egui::Color32::from_rgb(240, 64, 48)
        } else {
            egui::Color32::from_gray(200)
        };
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(x, rect.bottom() - h),
                egui::pos2(x + w - 0.5, rect.bottom()),
            ),
            0.0,
            color,
        );
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.take_frame();
        if self.last_refresh.elapsed() > Duration::from_millis(500)
            && self.last_touch.elapsed() > Duration::from_millis(700)
        {
            self.refresh_controls();
        }
        egui::Panel::top("top").show(ui, |ui| self.top_bar(ui));
        egui::Panel::right("side")
            .resizable(true)
            .default_size(380.0)
            .show(ui, |ui| self.side_panel(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            let error = self
                .capture
                .as_ref()
                .and_then(|c| c.shared.lock().unwrap().error.clone());
            if let Some(m) = self.message.as_ref().or(error.as_ref()) {
                ui.colored_label(egui::Color32::from_rgb(240, 64, 48), m);
            }
            match &self.texture {
                Some(t) => {
                    ui.centered_and_justified(|ui| {
                        // Mirroring swaps the texture's left and right edges: no pixels are copied.
                        let uv = if self.mirror {
                            egui::Rect::from_min_max(egui::pos2(1.0, 0.0), egui::pos2(0.0, 1.0))
                        } else {
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))
                        };
                        ui.add(
                            egui::Image::new((t.id(), t.size_vec2()))
                                .uv(uv)
                                .shrink_to_fit(),
                        );
                    });
                }
                None => {
                    ui.label("waiting for the first frame…");
                }
            }
        });
        // Keep refreshing control values even without new frames.
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }
}
