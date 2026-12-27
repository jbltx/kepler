use crate::{Failure, draw::Drawing, editor::Editor, show::Show};
use egui_winit::State;
use kepler_render::{Gpu, Screen};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

/// How long to wait before we look again whether somebody can see the window.
const HIDDEN: Duration = Duration::from_millis(100);

pub fn open<G: Show>(editor: Editor<G>, theme: Option<egui::Theme>) -> Result<(), Failure> {
    let events = EventLoop::new()
        .map_err(|e| format!("no window here: {e}\n--frames draws without a window"))?;
    let mut app = App {
        editor,
        theme,
        open: None,
        last_frame: None,
        failed: None,
    };
    events.run_app(&mut app)?;
    app.failed.map_or(Ok(()), Err)
}

struct App<G: Show> {
    editor: Editor<G>,
    theme: Option<egui::Theme>,
    /// Nothing before the system lets us open a window.
    open: Option<Open>,
    /// `None` if the time since then doesn't count.
    last_frame: Option<Instant>,
    failed: Option<Failure>,
}

struct Open {
    window: Arc<Window>,
    gpu: Gpu,
    screen: Screen<Arc<Window>>,
    drawing: Drawing,
    input: State,
}

impl Open {
    fn new(events: &ActiveEventLoop, theme: Option<egui::Theme>) -> Result<Self, Failure> {
        let attributes = Window::default_attributes()
            .with_title("Kepler editor")
            .with_inner_size(LogicalSize::new(1280, 800));
        let window = Arc::new(events.create_window(attributes)?);
        let (gpu, mut screen) =
            pollster::block_on(Screen::new(window.clone(), window.inner_size().into()))?;
        screen.allow_plain_view(&gpu)?;
        let context = egui::Context::default();
        #[allow(clippy::cast_possible_truncation)] // A scale is a small number.
        let input = State::new(
            context.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(gpu.device().limits().max_texture_dimension_2d as usize),
        );
        window.request_redraw();
        Ok(Self {
            drawing: Drawing::new(&gpu, screen.format(), context, theme),
            window,
            gpu,
            screen,
            input,
        })
    }
}

impl<G: Show> App<G> {
    /// Shows the next frame, and says when there has to be another one.
    fn draw(&mut self) -> Result<ControlFlow, Failure> {
        let Some(open) = &mut self.open else {
            return Ok(ControlFlow::Wait);
        };
        // This waits for the screen, so look at the time after it.
        let Some(frame) = open.screen.frame(&open.gpu)? else {
            self.last_frame = None;
            return Ok(ControlFlow::WaitUntil(Instant::now() + HIDDEN));
        };
        let now = Instant::now();
        if let Some(last) = self.last_frame.take() {
            self.editor.advance(now - last);
        }
        let input = open.input.take_egui_input(&open.window);
        let after = open
            .drawing
            .draw(&open.gpu, &frame, input, &mut self.editor);
        open.input
            .handle_platform_output(&open.window, after.platform);
        open.window.pre_present_notify();
        open.screen.show(&open.gpu, frame);
        if self.editor.is_playing() {
            self.last_frame = Some(now);
            open.window.request_redraw();
        } else if after.again.is_zero() {
            open.window.request_redraw();
        } else if let Some(again) = now.checked_add(after.again) {
            return Ok(ControlFlow::WaitUntil(again));
        }
        Ok(ControlFlow::Wait)
    }

    fn event(&mut self, events: &ActiveEventLoop, event: &WindowEvent) -> Result<(), Failure> {
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        match event {
            WindowEvent::RedrawRequested => {
                let next = self.draw()?;
                events.set_control_flow(next);
                return Ok(());
            }
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(size) => open.screen.resize(&open.gpu, (*size).into()),
            _ => {}
        }
        if open.input.on_window_event(&open.window, event).repaint {
            open.window.request_redraw();
        }
        Ok(())
    }

    fn end(&mut self, events: &ActiveEventLoop, result: Result<(), Failure>) {
        if let Err(e) = result {
            self.failed = Some(e);
            events.exit();
        }
    }
}

impl<G: Show> ApplicationHandler for App<G> {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.open.is_none() {
            let opened = Open::new(events, self.theme).map(|open| self.open = Some(open));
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
        let result = self.event(events, &event);
        self.end(events, result);
    }
}
