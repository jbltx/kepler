use crate::{Result, orbit::Orbit, player::Player};
use kepler_render::{Gpu, Renderer, Screen};
use std::{sync::Arc, time::Duration};
use web_time::Instant;
#[cfg(target_arch = "wasm32")]
use winit::platform::web::{EventLoopExtWebSys, WindowAttributesExtWebSys};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalPosition,
    event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
    window::{Window, WindowAttributes, WindowId},
};

/// How often the title changes. A person can't read faster, and it isn't free.
const TITLE: Duration = Duration::from_millis(250);
/// How long to wait before we look again whether somebody can see the window.
const HIDDEN: Duration = Duration::from_millis(100);

/// The graphics card is ready, or there is none.
type Opened = Result<Open>;

/// Plays until somebody closes the window.
#[cfg(not(target_arch = "wasm32"))]
pub fn play(bodies: u16) -> Result {
    let events = EventLoop::with_user_event()
        .build()
        .map_err(|e| format!("no window here: {e}\n--frames plays without a window"))?;
    let attributes = Window::default_attributes()
        .with_title("Kepler")
        .with_inner_size(winit::dpi::LogicalSize::new(1280, 800));
    let mut app = App::new(bodies, attributes, events.create_proxy());
    events.run_app(&mut app)?;
    app.failed.map_or(Ok(()), Err)
}

/// Plays in a canvas. It returns at once, and the browser calls us from then on.
#[cfg(target_arch = "wasm32")]
pub fn play(bodies: u16, canvas: web_sys::HtmlCanvasElement) -> Result {
    let events = EventLoop::with_user_event().build()?;
    let attributes = Window::default_attributes()
        .with_canvas(Some(canvas))
        // Or no key of the browser works, such as the one that loads the page again.
        .with_prevent_default(false);
    let app = App::new(bodies, attributes, events.create_proxy());
    events.spawn_app(app);
    Ok(())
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

struct App {
    player: Player,
    orbit: Orbit,
    bodies: u16,
    /// What window to open. `None` once that began.
    attributes: Option<WindowAttributes>,
    proxy: EventLoopProxy<Opened>,
    /// Nothing before the graphics card is ready.
    open: Option<Open>,
    cursor: Option<PhysicalPosition<f64>>,
    dragging: bool,
    failed: Option<Box<dyn std::error::Error>>,
}

struct Open {
    window: Arc<Window>,
    gpu: Gpu,
    screen: Screen<Arc<Window>>,
    renderer: Renderer,
    /// How long the frames took since the title changed, and how many there were.
    took: Duration,
    frames: u32,
}

impl Open {
    async fn new(window: Arc<Window>) -> Opened {
        let (gpu, screen) = Screen::new(window.clone(), window.inner_size().into()).await?;
        Ok(Self {
            renderer: Renderer::new(&gpu, screen.format()),
            window,
            gpu,
            screen,
            took: Duration::ZERO,
            frames: 0,
        })
    }

    /// Shows the next frame. `false` if nobody can see it.
    fn draw(&mut self, player: &mut Player, orbit: &Orbit) -> Result<bool> {
        // This waits for the screen, so look at the time after it.
        let Some(frame) = self.screen.frame(&self.gpu)? else {
            player.rest();
            return Ok(false);
        };
        if let Some(elapsed) = player.frame(Instant::now())? {
            self.took += elapsed;
            self.frames += 1;
        }
        self.renderer
            .draw(&self.gpu, &frame, &orbit.view(), &player.things());
        self.window.pre_present_notify();
        self.screen.show(&self.gpu, frame);

        // While paused there is a frame only if something changed.
        if self.took >= TITLE || player.is_paused() {
            let time = if player.is_paused() {
                "paused".into()
            } else {
                format!(
                    "{:.1} ms",
                    self.took.as_secs_f64() * 1000.0 / f64::from(self.frames)
                )
            };
            let (tick, hash) = (player.ticks(), player.hash()?);
            let title = format!("Kepler | tick {tick} | {hash:016x} | {time}");
            #[cfg(target_arch = "wasm32")]
            crate::web::status(&title);
            #[cfg(not(target_arch = "wasm32"))]
            self.window.set_title(&title);
            (self.took, self.frames) = (Duration::ZERO, 0);
        }
        Ok(true)
    }
}

impl App {
    fn new(bodies: u16, attributes: WindowAttributes, proxy: EventLoopProxy<Opened>) -> Self {
        Self {
            player: Player::new(bodies),
            orbit: Orbit::new(bodies),
            bodies,
            attributes: Some(attributes),
            proxy,
            open: None,
            cursor: None,
            dragging: false,
            failed: None,
        }
    }

    fn open(&mut self, events: &ActiveEventLoop) -> Result {
        let Some(attributes) = self.attributes.take() else {
            return Ok(());
        };
        let window = Arc::new(events.create_window(attributes)?);
        let proxy = self.proxy.clone();
        run(async move {
            // It fails if somebody closed the window meanwhile.
            let _ = proxy.send_event(Open::new(window).await);
        });
        Ok(())
    }

    fn event(&mut self, events: &ActiveEventLoop, event: WindowEvent) -> Result {
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(size) => open.screen.resize(&open.gpu, size.into()),
            // A browser gives a hidden page no frames, and doesn't say so with the next one.
            WindowEvent::Occluded(true) => self.player.rest(),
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
                let from = self.cursor.replace(position);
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
            #[cfg(target_arch = "wasm32")]
            crate::web::failed(&e.to_string());
            self.failed = Some(e);
            events.exit();
        }
    }
}

impl ApplicationHandler<Opened> for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        let opened = self.open(events);
        self.end(events, opened);
    }

    fn user_event(&mut self, events: &ActiveEventLoop, opened: Opened) {
        let opened = opened.map(|mut open| {
            // Nobody told the screen about a new size before this.
            open.screen
                .resize(&open.gpu, open.window.inner_size().into());
            open.window.request_redraw();
            self.open = Some(open);
        });
        self.end(events, opened);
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
