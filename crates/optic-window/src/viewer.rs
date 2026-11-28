//! A window that shows whatever frames it is sent: a camera preview, for
//! instance. Runs on the calling thread, which must be the main thread.

use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

use crate::ShowError;

/// One frame for [`view`].
#[derive(Clone, Debug)]
pub struct ViewFrame {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// `0x00RRGGBB` pixels, row-major.
    pub pixels: Vec<u32>,
    /// New window title, if it should change.
    pub title: Option<String>,
}

/// Why [`view`] returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewEnd {
    /// The user closed the window (or pressed Esc / Q).
    Closed,
    /// The sender hung up.
    SourceEnded,
}

/// Show frames from `frames` until the user closes the window, or until every
/// sender is dropped. Frames are drawn scaled to fit, keeping their aspect
/// ratio. Esc or Q closes the window while frames are still coming.
///
/// With `hold`, the window outlives its source: when every sender is dropped
/// it keeps showing the last frame until the user presses any key or closes
/// it, which is how a program shows a final result and waits to be dismissed.
pub fn view(frames: Receiver<ViewFrame>, title: &str, hold: bool) -> Result<ViewEnd, ShowError> {
    let event_loop = EventLoop::new().map_err(ShowError::EventLoop)?;
    let mut app = Viewer {
        frames,
        title: title.to_string(),
        hold,
        ended: false,
        current: None,
        window: None,
        surface: None,
        end: ViewEnd::Closed,
    };
    event_loop.run_app(&mut app).map_err(ShowError::EventLoop)?;
    Ok(app.end)
}

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

struct Viewer {
    frames: Receiver<ViewFrame>,
    title: String,
    hold: bool,
    /// The source has ended and a held window is waiting for a key.
    ended: bool,
    current: Option<ViewFrame>,
    window: Option<Rc<Window>>,
    surface: Option<Surface>,
    end: ViewEnd,
}

impl Viewer {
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
        buf.fill(0x0020_2020);
        if let Some(f) = &self.current {
            let (ww, wh) = (width as usize, height as usize);
            let s = (ww as f64 / f.width as f64).min(wh as f64 / f.height as f64);
            let (dw, dh) = (
                ((f.width as f64 * s) as usize).max(1),
                ((f.height as f64 * s) as usize).max(1),
            );
            let (ox, oy) = ((ww - dw.min(ww)) / 2, (wh - dh.min(wh)) / 2);
            for y in 0..dh.min(wh) {
                let sy = y * f.height / dh;
                for x in 0..dw.min(ww) {
                    buf[(oy + y) * ww + ox + x] = f.pixels[sy * f.width + x * f.width / dw];
                }
            }
        }
        let _ = buf.present();
    }
}

impl ApplicationHandler for Viewer {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(&self.title)
            .with_inner_size(PhysicalSize::new(960u32, 540u32));
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                eprintln!("cannot open a window: {e}");
                event_loop.exit();
                return;
            }
        };
        match softbuffer::Context::new(window.clone())
            .and_then(|c| Surface::new(&c, window.clone()))
        {
            Ok(s) => self.surface = Some(s),
            Err(e) => {
                eprintln!("cannot draw in the window: {e}");
                event_loop.exit();
                return;
            }
        }
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::Resized(_) => {
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        state: ElementState::Pressed,
                        ..
                    },
                ..
            } => {
                // A held window waits for any key; a live one for Esc or Q.
                if self.ended
                    || matches!(
                        logical_key.as_ref(),
                        Key::Named(NamedKey::Escape) | Key::Character("q")
                    )
                {
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.ended {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        // Drain to the newest frame; a preview never needs the stale ones.
        // The last frame a sender sends before hanging up is drawn too.
        let mut latest = None;
        let mut disconnected = false;
        loop {
            match self.frames.try_recv() {
                Ok(f) => latest = Some(f),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if let Some(f) = latest {
            if let (Some(t), Some(w)) = (&f.title, &self.window) {
                w.set_title(t);
            }
            self.current = Some(f);
            if let Some(w) = &self.window {
                w.request_redraw();
            }
        }
        if disconnected {
            self.end = ViewEnd::SourceEnded;
            if self.hold {
                self.ended = true;
                event_loop.set_control_flow(ControlFlow::Wait);
            } else {
                event_loop.exit();
            }
            return;
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(10),
        ));
    }
}
