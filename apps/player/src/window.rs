use crate::{Result, orbit::Orbit, player::Player};
use kepler_render::{Gpu, Renderer, Screen};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition},
    event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};

/// How often the title changes. A person can't read faster, and it isn't free.
const TITLE: Duration = Duration::from_millis(250);
/// How long to wait before we look again whether somebody can see the window.
const HIDDEN: Duration = Duration::from_millis(100);

pub fn play(bodies: u16) -> Result {
    let events = EventLoop::new()
        .map_err(|e| format!("no window here: {e}\n--frames plays without a window"))?;
    let mut app = App {
        player: Player::new(bodies),
        orbit: Orbit::new(bodies),
        bodies,
        open: None,
        dragged_from: None,
        dragging: false,
        failed: None,
    };
    events.run_app(&mut app)?;
    app.failed.map_or(Ok(()), Err)
}

struct App {
    player: Player,
    orbit: Orbit,
    bodies: u16,
    /// Nothing before the system lets us open a window.
    open: Option<Open>,
    dragged_from: Option<PhysicalPosition<f64>>,
    dragging: bool,
    failed: Option<Box<dyn std::error::Error>>,
}

struct Open {
    window: Arc<Window>,
    gpu: Gpu,
    screen: Screen<Arc<Window>>,
    renderer: Renderer,
    last_frame: Instant,
    /// Since the title changed.
    titled: Instant,
    frames: u32,
}

impl Open {
    fn new(events: &ActiveEventLoop) -> Result<Self> {
        let attributes = Window::default_attributes()
            .with_title("Kepler")
            .with_inner_size(LogicalSize::new(1280, 800));
        let window = Arc::new(events.create_window(attributes)?);
        let (gpu, screen) =
            pollster::block_on(Screen::new(window.clone(), window.inner_size().into()))?;
        window.request_redraw();
        Ok(Self {
            renderer: Renderer::new(&gpu, screen.format()),
            window,
            gpu,
            screen,
            last_frame: Instant::now(),
            titled: Instant::now(),
            frames: 0,
        })
    }

    /// Shows the next frame. `false` if nobody can see it.
    fn draw(&mut self, player: &mut Player, orbit: &Orbit) -> Result<bool> {
        // This waits for the screen, so look at the time after it.
        let Some(frame) = self.screen.frame(&self.gpu)? else {
            return Ok(false);
        };
        let elapsed = self.last_frame.elapsed();
        self.last_frame += elapsed;
        player.advance(elapsed)?;
        self.renderer
            .draw(&self.gpu, &frame, &orbit.view(), &player.things());
        self.window.pre_present_notify();
        self.screen.show(&self.gpu, frame);

        self.frames += 1;
        let since = self.titled.elapsed();
        // While paused there is a frame only if something changed.
        if since >= TITLE || player.is_paused() {
            let time = if player.is_paused() {
                "paused".into()
            } else {
                format!(
                    "{:.1} ms",
                    since.as_secs_f64() * 1000.0 / f64::from(self.frames)
                )
            };
            let (tick, hash) = (player.ticks(), player.hash()?);
            self.window
                .set_title(&format!("Kepler | tick {tick} | {hash:016x} | {time}"));
            (self.titled, self.frames) = (Instant::now(), 0);
        }
        Ok(true)
    }
}

impl App {
    fn event(&mut self, events: &ActiveEventLoop, event: WindowEvent) -> Result {
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(size) => open.screen.resize(&open.gpu, size.into()),
            WindowEvent::RedrawRequested => {
                if !open.draw(&mut self.player, &self.orbit)? {
                    events.set_control_flow(ControlFlow::WaitUntil(Instant::now() + HIDDEN));
                } else if !self.player.is_paused() {
                    open.window.request_redraw();
                }
                return Ok(());
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        state: ElementState::Pressed,
                        repeat,
                        ..
                    },
                ..
            } => match logical_key.as_ref() {
                // Only this one makes sense while a key is held.
                Key::Character("n" | "N") => self.player.step()?,
                _ if repeat => {}
                Key::Named(NamedKey::Space) => self.player.pause_or_go_on(),
                Key::Character("r" | "R") => self.player.restart(),
                Key::Character("b" | "B") => self.player.throw(self.orbit.throw()),
                Key::Character("c" | "C") => self.orbit = Orbit::new(self.bodies),
                _ => return Ok(()),
            },
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => self.dragging = state == ElementState::Pressed,
            WindowEvent::CursorMoved { position, .. } => {
                let from = self.dragged_from.replace(position);
                if let (true, Some(from)) = (self.dragging, from) {
                    let scale = open.window.scale_factor();
                    let way = |to: f64, from: f64| ((to - from) / scale) as f32;
                    self.orbit
                        .turn(way(position.x, from.x), way(position.y, from.y));
                }
            }
            WindowEvent::MouseWheel { delta, .. } => self.orbit.zoom(match delta {
                MouseScrollDelta::LineDelta(_, y) => y,
                MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32,
            }),
            WindowEvent::PinchGesture { delta, .. } => self.orbit.zoom(delta as f32 * 10.0),
            _ => return Ok(()),
        }
        // A paused scene is drawn only when something changed. More requests are still one frame.
        open.window.request_redraw();
        Ok(())
    }

    fn end(&mut self, events: &ActiveEventLoop, result: Result) {
        if let Err(e) = result {
            self.failed = Some(e);
            events.exit();
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.open.is_none() {
            let opened = Open::new(events).map(|open| self.open = Some(open));
            self.end(events, opened);
        }
    }

    fn new_events(&mut self, events: &ActiveEventLoop, cause: StartCause) {
        if let (StartCause::ResumeTimeReached { .. }, Some(open)) = (cause, &self.open) {
            events.set_control_flow(ControlFlow::Wait);
            open.window.request_redraw();
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let result = self.event(events, event);
        self.end(events, result);
    }
}
