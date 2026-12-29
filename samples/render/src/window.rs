//! A sample in a window, or in a canvas of a web page. The keys of the panel change it.

use crate::panel::DIAL_KEYS;
use crate::{Drawer, Result, Sample, State};
use kepler_render::{Gpu, Screen};
use std::sync::Arc;
use web_time::Instant;
#[cfg(target_arch = "wasm32")]
use winit::platform::web::{EventLoopExtWebSys, WindowAttributesExtWebSys};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalPosition,
    event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
    window::{Window, WindowAttributes, WindowId},
};

/// What a key does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// The switch with this number, from 1.
    Flip(usize),
    /// Dial `n` by this many steps.
    Turn(usize, f32),
    Split,
    /// The line of the split screen, by this share of the width.
    Move(f32),
    Panel,
    /// The frame rate and what the renderer drew.
    Stats,
    /// The camera as the sample has it.
    Reset,
}

/// What a key does in the samples, if anything.
#[must_use]
pub fn action(key: &Key) -> Option<Action> {
    match key.as_ref() {
        Key::Named(NamedKey::Tab) => Some(Action::Split),
        Key::Named(NamedKey::ArrowLeft) => Some(Action::Move(-0.05)),
        Key::Named(NamedKey::ArrowRight) => Some(Action::Move(0.05)),
        Key::Character(text) => {
            let c = text.chars().next()?;
            if let Some(n) = c.to_digit(10).filter(|n| *n > 0) {
                return Some(Action::Flip(n as usize));
            }
            for (i, (down, up, _)) in DIAL_KEYS.iter().enumerate() {
                if c == *down {
                    return Some(Action::Turn(i, -1.0));
                }
                if c == *up {
                    return Some(Action::Turn(i, 1.0));
                }
            }
            match c.to_ascii_lowercase() {
                'h' => Some(Action::Panel),
                'f' => Some(Action::Stats),
                'r' => Some(Action::Reset),
                _ => None,
            }
        }
        _ => None,
    }
}

/// What is shown over the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overlays {
    pub panel: bool,
    pub stats: bool,
}

impl Default for Overlays {
    fn default() -> Self {
        Self {
            panel: true,
            stats: true,
        }
    }
}

/// Changes `state` for `action`. `true` if the post passes have to be made again.
pub fn apply(sample: &Sample, state: &mut State, action: Action, shown: &mut Overlays) -> bool {
    match action {
        Action::Flip(n) => state.flip(sample, n),
        Action::Turn(n, steps) => {
            state.turn(sample, n, steps);
            n < sample.dials.len()
        }
        Action::Split => {
            state.next_split(sample);
            true
        }
        Action::Move(by) => {
            state.split_at = (state.split_at + by).clamp(0.05, 0.95);
            state.split.is_some()
        }
        Action::Panel => {
            shown.panel = !shown.panel;
            false
        }
        Action::Stats => {
            shown.stats = !shown.stats;
            false
        }
        Action::Reset => {
            (state.yaw, state.pitch, state.zoom) = (0.0, 0.0, 1.0);
            false
        }
    }
}

/// Opens a window with `sample` and runs until somebody closes it.
///
/// # Errors
/// If there is no window or graphics card here.
#[cfg(not(target_arch = "wasm32"))]
pub fn show(sample: Sample) -> Result {
    let attributes = Window::default_attributes()
        .with_title(format!("Kepler | {}", sample.title))
        .with_inner_size(winit::dpi::LogicalSize::new(1280, 720));
    let events = EventLoop::with_user_event()
        .build()
        .map_err(|e| format!("no window here: {e}\n--picture draws without one"))?;
    let mut app = App::new(sample, attributes, events.create_proxy());
    events.run_app(&mut app)?;
    match app.failed {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Shows `sample` in `canvas`. It returns at once, and the browser calls us from then on.
///
/// # Errors
/// If there is no event loop.
#[cfg(target_arch = "wasm32")]
pub fn show(sample: Sample, canvas: web_sys::HtmlCanvasElement) -> Result {
    let attributes = Window::default_attributes()
        .with_canvas(Some(canvas))
        .with_prevent_default(false);
    let events = EventLoop::with_user_event().build()?;
    let app = App::new(sample, attributes, events.create_proxy());
    events.spawn_app(app);
    Ok(())
}

type Opened = Result<Open>;

struct Open {
    window: Arc<Window>,
    gpu: Gpu,
    screen: Screen<Arc<Window>>,
    drawer: Drawer,
}

impl Open {
    async fn new(window: Arc<Window>) -> Opened {
        let (gpu, mut screen) = Screen::new(window.clone(), window.inner_size().into()).await?;
        // Several views are put side by side with their bytes as they are.
        screen.allow_plain_view(&gpu)?;
        let drawer = Drawer::new(&gpu, screen.format());
        Ok(Self {
            window,
            gpu,
            screen,
            drawer,
        })
    }
}

/// What the window shows, and how somebody turned it. It needs no event loop, so a test can make
/// one.
struct Viewer {
    sample: Sample,
    state: State,
    shown: Overlays,
    open: Option<Open>,
    start: Instant,
    /// When the last frame started, and how long the processor took to draw it: without the
    /// waits for the screen, which only say its refresh rate.
    last: Option<(Instant, f64)>,
    cursor: Option<PhysicalPosition<f64>>,
    dragging: bool,
}

impl Viewer {
    fn new(sample: Sample) -> Self {
        Self {
            state: State::new(&sample),
            sample,
            shown: Overlays::default(),
            open: None,
            start: Instant::now(),
            last: None,
            cursor: None,
            dragging: false,
        }
    }

    /// Whether somebody wants to leave.
    fn event(&mut self, event: WindowEvent) -> Result<bool> {
        // The graphics card may take a while, and closing must work meanwhile too.
        if matches!(event, WindowEvent::CloseRequested) {
            return Ok(true);
        }
        let Some(open) = &mut self.open else {
            return Ok(false);
        };
        match event {
            WindowEvent::Resized(size) => open.screen.resize(&open.gpu, size.into()),
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                if open.drawer.is_measured() != self.shown.stats {
                    open.drawer.set_measured(&open.gpu, self.shown.stats);
                    self.last = None;
                }
                if let Some((before, cpu)) = self.last {
                    let at = now.duration_since(self.start).as_secs_f64();
                    let interval = now.duration_since(before).as_secs_f64() * 1000.0;
                    open.drawer.tick(at, interval, cpu);
                }
                let mut cpu = 0.0;
                if let Some(frame) = open.screen.frame(&open.gpu)? {
                    let drawing = Instant::now();
                    let time = self.start.elapsed().as_secs_f32();
                    #[allow(clippy::cast_possible_truncation)] // A scale is small.
                    let scale = open.window.scale_factor() as f32;
                    let panel = self.shown.panel.then_some(scale);
                    open.drawer
                        .draw(&open.gpu, &frame, &self.sample, &self.state, time, panel);
                    if self.shown.stats {
                        open.drawer.draw_stats(&open.gpu, &frame, scale);
                    }
                    cpu = drawing.elapsed().as_secs_f64() * 1000.0;
                    open.window.pre_present_notify();
                    open.screen.show(&open.gpu, frame);
                }
                self.last = Some((now, cpu));
                open.window.request_redraw();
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
                if let Some(action) = action(&logical_key) {
                    let changed = apply(&self.sample, &mut self.state, action, &mut self.shown);
                    if changed {
                        open.drawer.set(&open.gpu, &self.sample, &self.state);
                    }
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => self.dragging = state.is_pressed(),
            WindowEvent::CursorMoved { position, .. } => {
                let from = self.cursor.replace(position);
                if let (Some(from), true) = (from, self.dragging) {
                    let scale = open.window.scale_factor();
                    #[allow(clippy::cast_possible_truncation)] // Small numbers.
                    let way = |to: f64, from: f64| ((to - from) / scale) as f32 * 0.006;
                    self.state.yaw -= way(position.x, from.x);
                    self.state.pitch += way(position.y, from.y);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                #[allow(clippy::cast_possible_truncation)] // Small numbers.
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32,
                };
                self.state.zoom = (self.state.zoom * 1.1_f32.powf(lines)).clamp(0.3, 4.0);
            }
            _ => {}
        }
        Ok(false)
    }
}

struct App {
    viewer: Viewer,
    attributes: Option<WindowAttributes>,
    proxy: EventLoopProxy<Opened>,
    failed: Option<Box<dyn std::error::Error>>,
}

impl App {
    fn new(sample: Sample, attributes: WindowAttributes, proxy: EventLoopProxy<Opened>) -> Self {
        Self {
            viewer: Viewer::new(sample),
            attributes: Some(attributes),
            proxy,
            failed: None,
        }
    }

    fn end(&mut self, events: &ActiveEventLoop, result: Result) {
        if let Err(e) = result {
            #[cfg(target_arch = "wasm32")]
            crate::web::failed(&e.to_string());
            self.failed = Some(e);
            events.exit();
        }
    }
}

impl ApplicationHandler<Opened> for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        let Some(attributes) = self.attributes.take() else {
            return;
        };
        match events.create_window(attributes) {
            Ok(window) => {
                let proxy = self.proxy.clone();
                let window = Arc::new(window);
                run(async move {
                    // It fails if somebody closed the window meanwhile.
                    let _ = proxy.send_event(Open::new(window).await);
                });
            }
            Err(e) => self.end(events, Err(e.into())),
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, opened: Opened) {
        let viewer = &mut self.viewer;
        let opened = opened.map(|mut open| {
            open.screen
                .resize(&open.gpu, open.window.inner_size().into());
            open.drawer.set(&open.gpu, &viewer.sample, &viewer.state);
            open.window.request_redraw();
            viewer.start = Instant::now();
            viewer.open = Some(open);
        });
        self.end(events, opened);
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match self.viewer.event(event) {
            Ok(true) => events.exit(),
            Ok(false) => {}
            Err(e) => self.end(events, Err(e)),
        }
    }
}

/// A browser can't wait, and the graphics card is ready only after we gave back control.
#[cfg(target_arch = "wasm32")]
fn run(future: impl Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(future);
}

#[cfg(not(target_arch = "wasm32"))]
fn run(future: impl Future<Output = ()>) {
    pollster::block_on(future);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples;
    use winit::keyboard::SmolStr;

    fn key(text: &str) -> Key {
        Key::Character(SmolStr::new(text))
    }

    #[test]
    fn keys_map_to_the_actions_of_the_panel() {
        assert_eq!(action(&key("3")), Some(Action::Flip(3)));
        assert_eq!(action(&key("0")), None);
        assert_eq!(action(&key("]")), Some(Action::Turn(0, 1.0)));
        assert_eq!(action(&key("[")), Some(Action::Turn(0, -1.0)));
        assert_eq!(action(&key("'")), Some(Action::Turn(1, 1.0)));
        assert_eq!(action(&key("H")), Some(Action::Panel));
        assert_eq!(action(&key("f")), Some(Action::Stats));
        assert_eq!(action(&key("r")), Some(Action::Reset));
        assert_eq!(action(&key("x")), None);
        assert_eq!(action(&Key::Named(NamedKey::Tab)), Some(Action::Split));
        assert_eq!(
            action(&Key::Named(NamedKey::ArrowLeft)),
            Some(Action::Move(-0.05))
        );
        assert_eq!(action(&Key::Named(NamedKey::Enter)), None);
    }

    #[test]
    fn closing_works_before_the_graphics_card_is_ready() {
        let mut viewer = Viewer::new(samples::find("materials").unwrap());
        assert!(viewer.open.is_none());
        let resized = WindowEvent::Resized(winit::dpi::PhysicalSize::new(10, 10));
        assert!(!viewer.event(resized).unwrap());
        assert!(viewer.event(WindowEvent::CloseRequested).unwrap());
    }

    #[test]
    fn only_what_changes_the_passes_makes_them_again() {
        let mut sample = samples::find("materials").unwrap();
        sample.dials.push(crate::Dial {
            stage: "tone_map",
            parameter: "exposure",
            label: "Exposure",
            start: 1.0,
            step: 0.1,
            least: 0.0,
            most: 2.0,
        });
        let mut state = State::new(&sample);
        let mut shown = Overlays::default();
        assert!(apply(&sample, &mut state, Action::Flip(1), &mut shown));
        assert!(!state.is_on("pictures"));
        assert!(!apply(&sample, &mut state, Action::Flip(9), &mut shown));
        assert!(apply(&sample, &mut state, Action::Turn(0, 1.0), &mut shown));
        assert!(!apply(
            &sample,
            &mut state,
            Action::Turn(5, 1.0),
            &mut shown
        ));
        // The line moves, but there is no split yet.
        assert!(!apply(&sample, &mut state, Action::Move(0.1), &mut shown));
        assert!(apply(&sample, &mut state, Action::Split, &mut shown));
        assert!(apply(&sample, &mut state, Action::Move(0.9), &mut shown));
        assert!((state.split_at - 0.95).abs() < 1e-6);
        assert!(!apply(&sample, &mut state, Action::Panel, &mut shown));
        assert!(!apply(&sample, &mut state, Action::Stats, &mut shown));
        assert_eq!(
            shown,
            Overlays {
                panel: false,
                stats: false
            }
        );
        state.yaw = 1.0;
        assert!(!apply(&sample, &mut state, Action::Reset, &mut shown));
        assert!(state.yaw == 0.0 && (state.zoom - 1.0).abs() < 1e-6);
    }
}
