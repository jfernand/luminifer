//! Live display adapter for `optic`: shows a stream of QR images in a window,
//! at a fixed frame rate, for a camera to read.
//!
//! A worker thread renders images ahead of the display through a bounded
//! queue, so QR encoding never stalls the event loop. The window scales each
//! image by the largest whole factor that fits, so modules stay crisp, and
//! centres it on white, which doubles as quiet zone.
//!
//! [`view`] is the other direction: a window that shows frames it is sent,
//! used by `optic-camera` as its preview.
//!
//! Keys: `Space` pauses, `F` or `F11` toggles fullscreen, `Esc` or `Q` quits.
//!
//! Pacing: frames advance on a timer, not on the display's vertical sync, so
//! a frame can be on screen for one refresh more or less than its share.
//! Upstream's advice holds: keep each frame up for at least two refreshes
//! (30 fps or less on a 60 Hz display) or cameras catch the transitions.

pub mod viewer;

pub use viewer::{ViewEnd, ViewFrame, view};

use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use optic::{FrameSource, GrayImage, Transmitter};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

/// Display settings.
#[derive(Clone, Debug)]
pub struct ShowConfig {
    /// Images per second.
    pub fps: f64,
    /// Start fullscreen (borderless).
    pub fullscreen: bool,
    /// Window title prefix.
    pub title: String,
    /// First image to show; a restarted display can resume where it stopped.
    pub start_tick: u32,
    /// Close the window by itself after this long (for unattended runs).
    pub exit_after: Option<Duration>,
}

impl Default for ShowConfig {
    fn default() -> Self {
        Self {
            fps: 15.0,
            fullscreen: false,
            title: "optic".into(),
            start_tick: 0,
            exit_after: None,
        }
    }
}

/// What happened during a display session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShowStats {
    /// Images shown.
    pub shown: u64,
    /// Ticks at which the renderer had no image ready, so the previous one
    /// stayed up for an extra period.
    pub late: u64,
    /// Seconds the window was open.
    pub seconds: u64,
}

/// Display errors.
#[derive(Debug)]
pub enum ShowError {
    /// The windowing system failed.
    EventLoop(winit::error::EventLoopError),
    /// The QR layer failed on the first image.
    Qr(optic::LinkError),
}

impl std::fmt::Display for ShowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EventLoop(e) => write!(f, "window: {e}"),
            Self::Qr(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ShowError {}

/// Open a window and show `tx`'s images until the user closes it.
pub fn show<S: FrameSource + Send + 'static>(
    mut tx: Transmitter<S>,
    config: ShowConfig,
) -> Result<ShowStats, ShowError> {
    // Render the first image here so a QR error surfaces before any window opens.
    let first = tx.image(config.start_tick).map_err(ShowError::Qr)?;
    let (send, recv) = mpsc::sync_channel::<GrayImage>(8);
    let start = config.start_tick;
    std::thread::spawn(move || {
        for tick in start.wrapping_add(1).. {
            let Ok(img) = tx.image(tick) else { break };
            if send.send(img).is_err() {
                break;
            }
        }
    });

    let event_loop = EventLoop::new().map_err(ShowError::EventLoop)?;
    let period = Duration::from_secs_f64(1.0 / config.fps.max(0.1));
    let mut app = App {
        size: (first.width, first.height),
        current: Some(first),
        recv,
        config,
        period,
        next_at: Instant::now() + period,
        opened: Instant::now(),
        paused: false,
        window: None,
        surface: None,
        stats: ShowStats {
            shown: 1,
            ..Default::default()
        },
        last_title: Instant::now(),
        shown_at_title: 1,
    };
    event_loop.run_app(&mut app).map_err(ShowError::EventLoop)?;
    app.stats.seconds = app.opened.elapsed().as_secs();
    Ok(app.stats)
}

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

struct App {
    size: (usize, usize),
    current: Option<GrayImage>,
    recv: Receiver<GrayImage>,
    config: ShowConfig,
    period: Duration,
    next_at: Instant,
    opened: Instant,
    paused: bool,
    window: Option<Rc<Window>>,
    surface: Option<Surface>,
    stats: ShowStats,
    last_title: Instant,
    shown_at_title: u64,
}

impl App {
    fn draw(&mut self) {
        let (Some(window), Some(surface)) = (&self.window, &mut self.surface) else {
            return;
        };
        let PhysicalSize { width, height } = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(width), NonZeroU32::new(height)) else {
            return;
        };
        if surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buf) = surface.buffer_mut() else {
            return;
        };
        buf.fill(0x00ff_ffff);
        if let Some(img) = &self.current {
            let (ww, wh) = (width as usize, height as usize);
            // Whole-number scaling keeps every module the same size; only an
            // image larger than the window is shrunk, by nearest neighbour.
            let k = (ww / img.width).min(wh / img.height);
            let (dw, dh) = if k >= 1 {
                (img.width * k, img.height * k)
            } else {
                let s = (ww as f64 / img.width as f64).min(wh as f64 / img.height as f64);
                (
                    (img.width as f64 * s) as usize,
                    (img.height as f64 * s) as usize,
                )
            };
            let (ox, oy) = ((ww - dw) / 2, (wh - dh) / 2);
            for y in 0..dh {
                let sy = y * img.height / dh;
                let row = &mut buf[(oy + y) * ww + ox..(oy + y) * ww + ox + dw];
                for (x, px) in row.iter_mut().enumerate() {
                    let v = u32::from(img.pixels[sy * img.width + x * img.width / dw]);
                    *px = v << 16 | v << 8 | v;
                }
            }
        }
        let _ = buf.present();
    }

    fn update_title(&mut self) {
        let Some(window) = &self.window else { return };
        let dt = self.last_title.elapsed().as_secs_f64();
        if dt < 1.0 && !self.paused {
            return;
        }
        let rate = (self.stats.shown - self.shown_at_title) as f64 / dt;
        let state = if self.paused {
            "paused".to_string()
        } else {
            format!("{rate:.1} fps")
        };
        window.set_title(&format!(
            "{} — {} images, {state}, {} late — Space pause · F fullscreen · Esc quit",
            self.config.title, self.stats.shown, self.stats.late
        ));
        self.last_title = Instant::now();
        self.shown_at_title = self.stats.shown;
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let mut attrs = Window::default_attributes()
            .with_title(&self.config.title)
            .with_inner_size(PhysicalSize::new(self.size.0 as u32, self.size.1 as u32));
        if self.config.fullscreen {
            attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(None)));
        }
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                eprintln!("cannot open a window: {e}");
                event_loop.exit();
                return;
            }
        };
        let surface =
            softbuffer::Context::new(window.clone()).and_then(|c| Surface::new(&c, window.clone()));
        match surface {
            Ok(s) => self.surface = Some(s),
            Err(e) => {
                eprintln!("cannot draw in the window: {e}");
                event_loop.exit();
                return;
            }
        }
        self.window = Some(window);
        self.opened = Instant::now();
        self.next_at = Instant::now() + self.period;
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(_) => {
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => match logical_key.as_ref() {
                Key::Named(NamedKey::Escape) | Key::Character("q") => event_loop.exit(),
                Key::Named(NamedKey::Space) => {
                    self.paused = !self.paused;
                    self.next_at = Instant::now() + self.period;
                    self.update_title();
                }
                Key::Named(NamedKey::F11) | Key::Character("f") => {
                    if let Some(w) = &self.window {
                        let full = w.fullscreen().is_some();
                        w.set_fullscreen((!full).then_some(Fullscreen::Borderless(None)));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self
            .config
            .exit_after
            .is_some_and(|d| self.opened.elapsed() >= d)
        {
            event_loop.exit();
            return;
        }
        let now = Instant::now();
        if !self.paused && now >= self.next_at {
            match self.recv.try_recv() {
                Ok(img) => {
                    self.current = Some(img);
                    self.stats.shown += 1;
                }
                Err(TryRecvError::Empty) => self.stats.late += 1,
                Err(TryRecvError::Disconnected) => {}
            }
            self.next_at += self.period;
            if self.next_at < now {
                // Fell more than a period behind (a stalled compositor, a
                // drag): restart the clock rather than flash frames to catch up.
                self.next_at = now + self.period;
            }
            if let Some(w) = &self.window {
                w.request_redraw();
            }
            self.update_title();
        }
        event_loop.set_control_flow(if self.paused {
            ControlFlow::Wait
        } else {
            ControlFlow::WaitUntil(self.next_at)
        });
    }
}
