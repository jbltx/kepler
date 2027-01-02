#[cfg(not(target_arch = "wasm32"))]
use crate::file;
use crate::{
    Result,
    calm::Calm,
    cues::Told,
    hud::Hud,
    keys,
    orbit::Orbit,
    player::{Owner, Player},
    scene::Pile,
    settings::{PLATFORM, Settings},
    show::{Controls, Show},
};
use kepler_audio::{Audio, Cue, Kind, Sounds, space::Listener};
use kepler_render::{Gpu, Renderer, Screen};
use kepler_ui::Screen as Shown;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use web_time::Instant;
#[cfg(target_arch = "wasm32")]
use winit::platform::web::{EventLoopExtWebSys, WindowAttributesExtWebSys};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalPosition,
    event::MouseButton,
    event::{KeyEvent, MouseScrollDelta, StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey, PhysicalKey},
    window::{Window, WindowAttributes, WindowId},
};

/// How often the status line changes. A person can't read faster, and it isn't free.
const STATUS: Duration = Duration::from_millis(250);
/// The name of the native window. The tick, hash and frame time go in the overlay, not here: on
/// macOS each new title leaks, and the frame time grows with it (#817).
const NAME: &str = "Kepler";
/// The name while paused.
const NAME_PAUSED: &str = "Kepler (paused)";
/// How long to wait before we look again whether somebody can see the window.
const HIDDEN: Duration = Duration::from_millis(100);
/// As [`HIDDEN`], for a run shared with others, which goes on meanwhile: about a tick.
const HIDDEN_SHARED: Duration = Duration::from_millis(15);

/// The graphics card is ready, or there is none.
type Opened = Result<Open>;

/// The sound table of a game and the real files that it names.
type Table = (Sounds, &'static kepler_audio::Files);

/// Plays a pile with this many bodies in a window until somebody closes it.
#[cfg(not(target_arch = "wasm32"))]
pub fn play_pile(bodies: u16, post: bool) -> Result {
    let attributes = Window::default_attributes()
        .with_title(NAME)
        .with_inner_size(winit::dpi::LogicalSize::new(1280, 800));
    open(
        Player::new(Pile { bodies }),
        Orbit::new(bodies),
        None,
        (attributes, post),
        (vec![], (Sounds::default(), &[])),
        Settings::new(crate::look::Look::plain(), PLATFORM)?,
    )
}

/// Plays a project in a window until somebody closes it, with its screens. With an `owner`, it
/// shows the run that a server owns or that peers share, and the keys send for the seat that they
/// give. `written` is where the replay goes when the window closes, or the hashes restored from a
/// server.
#[cfg(not(target_arch = "wasm32"))]
pub fn play_project(
    (show, controls): (crate::project::ProjectShow, crate::drive::Drive),
    (screens, table): (Vec<Shown>, crate::presented::Table),
    (look, post): (crate::look::Look, bool),
    owner: Option<Owner<crate::project::Played>>,
    written: Option<PathBuf>,
) -> Result {
    let attributes = Window::default_attributes()
        .with_title(NAME)
        .with_inner_size(winit::dpi::LogicalSize::new(1280, 800));
    let settings = Settings::kept(look, &show.project().name, PLATFORM)?.with_menu(&screens);
    open(
        Player::owned(show, owner),
        controls,
        written,
        (attributes, post),
        (screens, (table.sounds, table.files)),
        settings,
    )
}

/// Plays a project in a canvas, with its screens. It returns at once, and the browser calls us from
/// then on. With an `owner`, it shows the run that a host or a server owns, and the keys send for
/// the seat that the owner gives.
#[cfg(target_arch = "wasm32")]
pub fn play_project(
    (show, controls): (crate::project::ProjectShow, crate::drive::Drive),
    (screens, table): (Vec<Shown>, crate::presented::Table),
    (look, post): (crate::look::Look, bool),
    canvas: web_sys::HtmlCanvasElement,
    owner: Option<Owner<crate::project::Played>>,
) -> Result {
    let settings = Settings::kept(look, &show.project().name, PLATFORM)?.with_menu(&screens);
    open(
        Player::owned(show, owner),
        controls,
        None,
        (on_canvas(canvas), post),
        (screens, (table.sounds, table.files)),
        settings,
    )
}

/// Plays a pile with this many bodies in a canvas, as [`play_project`] does a project.
#[cfg(target_arch = "wasm32")]
pub fn play_pile(bodies: u16, canvas: web_sys::HtmlCanvasElement, post: bool) -> Result {
    open(
        Player::new(Pile { bodies }),
        Orbit::new(bodies),
        None,
        (on_canvas(canvas), post),
        (vec![], (Sounds::default(), &[])),
        Settings::new(crate::look::Look::plain(), PLATFORM)?,
    )
}

#[cfg(target_arch = "wasm32")]
fn on_canvas(canvas: web_sys::HtmlCanvasElement) -> WindowAttributes {
    Window::default_attributes()
        .with_canvas(Some(canvas))
        // Or no key of the browser works, such as the one that loads the page again.
        .with_prevent_default(false)
}

fn open<S, C>(
    player: Player<S>,
    controls: C,
    replay: Option<PathBuf>,
    (attributes, post): (WindowAttributes, bool),
    (screens, table): (Vec<Shown>, Table),
    settings: Settings,
) -> Result
where
    S: Show + 'static,
    C: Controls<S::Game> + 'static,
{
    let events = EventLoop::with_user_event().build();
    #[cfg(not(target_arch = "wasm32"))]
    let events =
        events.map_err(|e| format!("no window here: {e}\n--frames plays without a window"));
    let events = events?;
    let mut app = App::new(player, controls, attributes, events.create_proxy(), table);
    app.replay = replay;
    app.screens = screens;
    app.post = post;
    app.settings = Some(settings);
    #[cfg(target_arch = "wasm32")]
    {
        crate::web::help(&keys_of(&app.player, &app.controls));
        events.spawn_app(app);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        events.run_app(&mut app)?;
        if let Some(e) = app.failed {
            return Err(e);
        }
        if let Some(path) = &app.replay {
            if app.player.has_server() {
                file::save_restored(path, app.player.restored())?;
            } else {
                file::save(path, &app.player.replay()?)?;
            }
        }
    }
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

/// Puts the camera where it wants to be, without the way to there.
pub fn arrive<S: Show>(player: &Player<S>, controls: &mut impl Controls<S::Game>) {
    player.picture().aim(controls, Duration::MAX);
}

/// Hands the controls the seat that the server gave, once it gave it or another one. `seated` is
/// the seat in effect: none while the person watches, though the server keeps their seat, so that
/// the seat is given again once they drive.
pub fn seat<S: Show>(
    player: &Player<S>,
    controls: &mut impl Controls<S::Game>,
    seated: &mut Option<(u32, String)>,
) {
    let watches = player.watches();
    if watches {
        controls.watch();
    }
    let seat = if watches { None } else { player.seat() };
    if seat != *seated {
        if let Some((number, role)) = &seat {
            controls.seat(*number, role);
        }
        #[cfg(target_arch = "wasm32")]
        crate::web::help(&keys_of(player, controls));
        *seated = seat;
    }
}

/// What the keys do for the person. Nothing while a server or a host runs the project and gave them
/// no seat: who only watches steers nobody.
#[cfg(any(target_arch = "wasm32", test))]
pub fn keys_of<S: Show>(player: &Player<S>, controls: &impl Controls<S::Game>) -> String {
    if player.is_owned() && (player.seat().is_none() || player.watches()) {
        return String::new();
    }
    controls.help()
}

/// Starts a new round, as Enter does. A key held through it goes on in the new round at once.
pub fn again<S: Show>(player: &mut Player<S>, controls: &mut impl Controls<S::Game>) {
    player.restart();
    player.input(controls.held());
    arrive(player, controls);
}

/// Whether a key may be a shortcut of the player, such as P for a pause. A key that the game reads
/// is the game's alone, so an action on P never pauses too. The game reads where a key is, and the
/// shortcuts read the letter on it: asking the game about the place is right on any layout.
fn is_free<G: kepler_replay::Game>(controls: &impl Controls<G>, key: PhysicalKey) -> bool {
    match key {
        PhysicalKey::Code(code) => !controls.uses(&keys::key(code)),
        PhysicalKey::Unidentified(_) => true,
    }
}

/// Says why there is no sound, or not the real one. The game goes on.
pub fn note(why: &str) {
    #[cfg(target_arch = "wasm32")]
    crate::web::status(why);
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{why}");
}

/// Gives the person a replay, or the hashes restored from the server of a joined run. If that
/// doesn't work, the game still goes on.
#[cfg(target_arch = "wasm32")]
fn save<S: Show>(player: &Player<S>, _: Option<&Path>) {
    if player.has_server() {
        crate::web::save_hashes(&crate::hashes::restored(player.restored()));
        return;
    }
    match player.replay() {
        Ok(replay) => crate::web::save(&replay),
        Err(e) => crate::web::status(&e.to_string()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn save<S: Show>(player: &Player<S>, path: Option<&Path>) {
    if player.has_server() {
        let path = path.unwrap_or(crate::hashes::DEFAULT_RESTORED.as_ref());
        if let Err(e) = file::save_restored(path, player.restored()) {
            eprintln!("{e}");
        }
        return;
    }
    let path = path.unwrap_or(file::DEFAULT.as_ref());
    if let Err(e) = player.replay().and_then(|r| file::save(path, &r)) {
        eprintln!("{e}");
    }
}

struct App<S: Show, C> {
    player: Player<S>,
    controls: C,
    /// The seat that the controls send for, once the server of a project gave one.
    seated: Option<(u32, String)>,
    /// The file for a replay, or for the hashes restored from the server of a joined run, if
    /// somebody named one.
    replay: Option<PathBuf>,
    /// What window to open. `None` once that began.
    attributes: Option<WindowAttributes>,
    /// Of the game, until the window is open.
    screens: Vec<Shown>,
    /// Whether the picture has post effects. `E` changes it, and the preset says which.
    post: bool,
    /// The game's look and presets, until the window is open.
    settings: Option<Settings>,
    proxy: EventLoopProxy<Opened>,
    /// Nothing before the graphics card is ready.
    open: Option<Open>,
    cursor: Option<PhysicalPosition<f64>>,
    /// Then a key is for the system or the browser.
    is_command: bool,
    /// Wheel events that still come after C.
    calm: Calm,
    /// Silent until the device is open. A browser lets a page play only after a click or a key.
    audio: Audio,
    /// The real files of the sounds, for the device.
    files: &'static kepler_audio::Files,
    /// Whether to open it at the next input.
    wants_audio: bool,
    /// The loops that play now, so that the device starts them when it opens.
    held: Held,
    failed: Option<Box<dyn std::error::Error>>,
}

/// Where the sounds of a frame are heard from: the camera, and where each thing is drawn.
struct Heard {
    listener: Listener,
    emitters: std::collections::BTreeMap<u64, kepler_audio::space::Point>,
    seconds: f32,
}

fn array(v: kepler_math::Vec3) -> kepler_audio::space::Point {
    [v.x, v.y, v.z]
}

struct Open {
    window: Arc<Window>,
    gpu: Gpu,
    screen: Screen<Arc<Window>>,
    renderer: Renderer,
    hud: Hud,
    /// The quality presets, and their menu. `G` opens it.
    settings: Settings,
    /// How long the frames took since the status changed, and how many there were.
    took: Duration,
    frames: u32,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    title: Title,
    refresh: Refresh,
}

/// When the status line changes: every [`STATUS`] while the game goes on, on each frame while
/// paused, and on the first frame after, so that it never shows a state the game has left.
#[derive(Default)]
struct Refresh {
    was_paused: bool,
}

impl Refresh {
    fn due(&mut self, took: Duration, paused: bool) -> bool {
        let resumed = std::mem::replace(&mut self.was_paused, paused);
        took >= STATUS || paused || resumed
    }
}

/// The title of the native window, which changes only when its text does. A page has its own.
#[derive(Default)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct Title {
    shown: Option<&'static str>,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
impl Title {
    /// The title to give the window, if it isn't the one it has.
    fn next(&mut self, paused: bool) -> Option<&'static str> {
        let title = if paused { NAME_PAUSED } else { NAME };
        (self.shown.replace(title) != Some(title)).then_some(title)
    }
}

impl Open {
    /// The first frame runs the kept preset of `settings`.
    async fn new(window: Arc<Window>, screens: Vec<Shown>, settings: Settings) -> Opened {
        let (gpu, screen) = Screen::new(window.clone(), window.inner_size().into()).await?;
        let renderer = Renderer::new(&gpu, screen.format());
        Ok(Self {
            renderer,
            settings,
            hud: Hud::new(&gpu, screen.format(), screens),
            window,
            gpu,
            screen,
            took: Duration::ZERO,
            frames: 0,
            // The window opens with this one.
            title: Title { shown: Some(NAME) },
            refresh: Refresh::default(),
        })
    }

    /// Shows the next frame. `false` if nobody can see it.
    fn draw<S: Show>(
        &mut self,
        player: &mut Player<S>,
        controls: &mut impl Controls<S::Game>,
        post: bool,
    ) -> Result<Option<Heard>> {
        // This waits for the screen, so look at the time after it.
        let Some(frame) = self.screen.frame(&self.gpu)? else {
            player.hidden(Instant::now())?;
            return Ok(None);
        };
        let elapsed = player.frame(Instant::now())?;
        if let Some(elapsed) = elapsed {
            self.took += elapsed;
            self.frames += 1;
        }
        let size = self.window.inner_size();
        controls.shape(size.width as f32 / size.height as f32);
        let picture = player.picture();
        picture.film(controls, elapsed.unwrap_or_default());
        self.settings.apply(&mut self.renderer, &self.gpu, post);
        self.renderer.draw_with_figures(
            &self.gpu,
            &frame,
            &controls.view(),
            &picture.things,
            &[],
            &picture.figures,
        );
        // Before the HUD draws, so the frame shows its own tick and hash. While paused there is a
        // frame only if something changed.
        let paused = player.is_paused();
        if self.refresh.due(self.took, paused) {
            let time = if paused {
                "paused".into()
            } else if self.frames == 0 {
                "-".into()
            } else {
                format!(
                    "{:.1} ms",
                    self.took.as_secs_f64() * 1000.0 / f64::from(self.frames)
                )
            };
            let (tick, hash) = (player.ticks(), player.hash()?);
            let mut status = format!("{} | tick {tick} | {hash:016x} | {time}", player.status());
            if let Err(e) = self.renderer.complete() {
                status += &format!(" | {e}");
            }
            #[cfg(target_arch = "wasm32")]
            crate::web::status(&status);
            #[cfg(not(target_arch = "wasm32"))]
            {
                self.hud.status = status;
                if let Some(title) = self.title.next(paused) {
                    self.window.set_title(title);
                }
            }
            (self.took, self.frames) = (Duration::ZERO, 0);
        }

        let scale = self.window.scale_factor() as f32;
        let world = crate::hud::World {
            tags: &picture.tags,
            view: &controls.view(),
            occluders: &picture.things,
        };
        let mut values = player.values();
        self.settings.show(&mut values);
        self.hud.draw(&self.gpu, &frame, &world, &values, scale);
        self.window.pre_present_notify();
        self.screen.show(&self.gpu, frame);
        let view = controls.view();
        Ok(Some(Heard {
            listener: Listener::looking(array(view.eye), array(view.target)),
            emitters: picture.emitters,
            seconds: elapsed.unwrap_or_default().as_secs_f32(),
        }))
    }
}

impl<S: Show, C: Controls<S::Game>> App<S, C> {
    fn new(
        player: Player<S>,
        controls: C,
        attributes: WindowAttributes,
        proxy: EventLoopProxy<Opened>,
        (sounds, files): Table,
    ) -> Self {
        let mut app = Self {
            player,
            controls,
            seated: None,
            replay: None,
            attributes: Some(attributes),
            screens: vec![],
            post: true,
            settings: None,
            proxy,
            open: None,
            cursor: None,
            is_command: false,
            calm: Calm::default(),
            audio: Audio::silent(sounds),
            files,
            wants_audio: true,
            held: Held::default(),
            failed: None,
        };
        // A browser waits for the first input.
        #[cfg(not(target_arch = "wasm32"))]
        app.open_audio();
        arrive(&app.player, &mut app.controls);
        app
    }

    /// Once. Without a device the game goes on in silence.
    fn open_audio(&mut self) {
        if !std::mem::take(&mut self.wants_audio) {
            return;
        }
        match Audio::open(self.audio.sounds().clone(), self.files) {
            Ok(mut audio) => {
                for problem in audio.problems() {
                    note(problem);
                }
                for cue in &self.held.0 {
                    audio.hear(cue);
                }
                self.audio = audio;
            }
            Err(e) => note(&e),
        }
    }

    /// Plays the cues of the ticks since the last frame, from where `heard` says things are.
    fn listen(&mut self, heard: Option<&Heard>) {
        listen(&mut self.player, &mut self.audio, &mut self.held, heard);
    }

    fn open(&mut self, events: &ActiveEventLoop) -> Result {
        let Some(attributes) = self.attributes.take() else {
            return Ok(());
        };
        let window = Arc::new(events.create_window(attributes)?);
        let proxy = self.proxy.clone();
        let screens = std::mem::take(&mut self.screens);
        let settings = self.settings.take().ok_or("the window opens once")?;
        run(async move {
            // It fails if somebody closed the window meanwhile.
            let _ = proxy.send_event(Open::new(window, screens, settings).await);
        });
        Ok(())
    }

    fn event(&mut self, events: &ActiveEventLoop, event: WindowEvent) -> Result {
        if let WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. } = event {
            self.open_audio();
        }
        let Some(open) = &mut self.open else {
            return Ok(());
        };
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(size) => open.screen.resize(&open.gpu, size.into()),
            // A browser gives a hidden page no frames, and doesn't say so with the next one.
            WindowEvent::Occluded(true) => self.player.hidden(Instant::now())?,
            WindowEvent::RedrawRequested => {
                // A server that forgets the actions after each tick gets them again for each one.
                self.player.hold(self.controls.held());
                let heard = open.draw(&mut self.player, &mut self.controls, self.post)?;
                let window = open.window.clone();
                seat(&self.player, &mut self.controls, &mut self.seated);
                self.listen(heard.as_ref());
                if heard.is_none() {
                    // Others wait for each tick of a shared run.
                    let is_shared = self.player.peers().is_some();
                    let unseen = if is_shared { HIDDEN_SHARED } else { HIDDEN };
                    events.set_control_flow(ControlFlow::WaitUntil(Instant::now() + unseen));
                } else if !self.player.is_paused() {
                    window.request_redraw();
                }
                return Ok(());
            }
            // We don't hear of a key that goes up now, and the own character would walk on forever.
            WindowEvent::Focused(false) => self.player.input(self.controls.release()),
            WindowEvent::ModifiersChanged(modifiers) => {
                let keys = modifiers.state();
                self.is_command = keys.super_key() || keys.control_key();
                // A Mac doesn't say either which keys go up meanwhile.
                if self.is_command {
                    self.player.input(self.controls.release());
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key,
                        logical_key,
                        state,
                        repeat,
                        ..
                    },
                ..
            } => {
                let down = state.is_pressed();
                if down && self.is_command {
                    return Ok(());
                }
                if let (PhysicalKey::Code(code), true) = (physical_key, down)
                    && open.settings.key(&keys::key(code))
                {
                    // The open menu takes its keys from the game and the shortcuts.
                    open.window.request_redraw();
                    return Ok(());
                }
                if let (PhysicalKey::Code(code), false) = (physical_key, repeat) {
                    let inputs = self.controls.key(&keys::key(code), down);
                    self.player.input(inputs);
                }
                match logical_key.as_ref() {
                    _ if !down || !is_free(&self.controls, physical_key) => {}
                    // Only this one makes sense while a key is held.
                    Key::Character("n" | "N") => self.player.step()?,
                    _ if repeat => {}
                    // A project may have other plans for Space and R.
                    Key::Character("p" | "P") => self.player.pause_or_go_on(),
                    Key::Character("k" | "K") => open.hud.keys = !open.hud.keys,
                    Key::Character("g" | "G") => open.settings.toggle(),
                    Key::Character("e" | "E") => {
                        // The next frame runs the preset with them or without.
                        self.post = !self.post;
                        note(if self.post {
                            "post effects on"
                        } else {
                            "post effects off"
                        });
                    }
                    Key::Named(NamedKey::Enter) => {
                        again(&mut self.player, &mut self.controls);
                        self.audio.quiet();
                        self.held = Held::default();
                    }
                    Key::Character("c" | "C") => {
                        self.controls.reset();
                        self.calm.reset(Instant::now());
                    }
                    Key::Character("v" | "V") => {
                        save(&self.player, self.replay.as_deref());
                        // Playing it again took a while, and that time doesn't count.
                        self.player.rest();
                    }
                    _ => {}
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let scale = open.window.scale_factor() as f32;
                let size = open.window.inner_size().into();
                let on_menu = |settings: &mut Settings, at: PhysicalPosition<f64>| {
                    settings.click([at.x as f32, at.y as f32], size, scale)
                };
                if let (true, MouseButton::Left, Some(at)) =
                    (state.is_pressed(), button, self.cursor)
                    && on_menu(&mut open.settings, at)
                {
                    // A click on the menu is no action of the game.
                } else if let Some(button) = keys::button(button) {
                    let inputs = self.controls.key(button, state.is_pressed());
                    self.player.input(inputs);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(from) = self.cursor.replace(position) {
                    let scale = open.window.scale_factor();
                    let way = |to: f64, from: f64| ((to - from) / scale) as f32;
                    self.controls
                        .mouse(way(position.x, from.x), way(position.y, from.y));
                }
            }
            WindowEvent::MouseWheel { .. } | WindowEvent::PinchGesture { .. }
                if !self.calm.zooms(Instant::now()) =>
            {
                return Ok(());
            }
            WindowEvent::MouseWheel { delta, .. } => self.controls.zoom(match delta {
                MouseScrollDelta::LineDelta(_, y) => y,
                MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32,
            }),
            WindowEvent::PinchGesture { delta, .. } => self.controls.zoom(delta as f32 * 10.0),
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

impl<S: Show, C: Controls<S::Game>> ApplicationHandler<Opened> for App<S, C> {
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

/// Plays the cues of the ticks since the last call. A round that another player started stops the
/// last round's sounds first, as Enter does: no `Remove` of its loops ever comes.
fn listen<S: Show>(
    player: &mut Player<S>,
    audio: &mut impl Ears,
    held: &mut Held,
    heard: Option<&Heard>,
) {
    let again = player.started_again();
    sound(audio, held, again, heard, player.heard());
}

/// Quiet `again`, after a start, then where things are, then the cues. A sound starts where its
/// emitter is at that moment, and a quiet forgets where they were: an emitter placed after its
/// cue would start its sound at the listener, full and centred.
fn sound(
    audio: &mut impl Ears,
    held: &mut Held,
    again: bool,
    heard: Option<&Heard>,
    cues: Vec<Told>,
) {
    if again {
        audio.quiet();
        *held = Held::default();
    }
    if let Some(heard) = heard {
        audio.place(heard);
    }
    for Told {
        id,
        mut cue,
        is_taken_back,
    } in cues
    {
        if is_taken_back {
            if !audio.sounds().loops(&cue.tag, &cue.effect) {
                audio.fade(id);
                continue;
            }
            // The loop ends that never started, or goes on that never ended.
            cue.kind = match cue.kind {
                Kind::Add => Kind::Remove,
                Kind::Remove => Kind::Add,
                Kind::Execute => continue,
            };
        }
        held.hear(audio.sounds(), &cue);
        audio.hear(&cue, id);
    }
}

/// What [`sound`] asks of the audio. A test writes down the order.
trait Ears {
    fn sounds(&self) -> &Sounds;
    fn quiet(&mut self);
    fn place(&mut self, heard: &Heard);
    fn hear(&mut self, cue: &Cue, id: u64);
    fn fade(&mut self, id: u64);
}

impl Ears for Audio {
    fn sounds(&self) -> &Sounds {
        Audio::sounds(self)
    }

    fn quiet(&mut self) {
        Audio::quiet(self);
    }

    fn place(&mut self, heard: &Heard) {
        Audio::place(self, heard.listener, &heard.emitters, heard.seconds);
    }

    fn hear(&mut self, cue: &Cue, id: u64) {
        Audio::hear_as(self, cue, id);
    }

    fn fade(&mut self, id: u64) {
        Audio::fade(self, id);
    }
}

/// The `Add` cues of loops without their `Remove` yet, as [`Audio`] heard them.
#[derive(Default)]
struct Held(Vec<Cue>);

impl Held {
    fn hear(&mut self, sounds: &Sounds, cue: &Cue) {
        if !sounds.loops(&cue.tag, &cue.effect) {
            return;
        }
        match cue.kind {
            Kind::Add => self.0.push(cue.clone()),
            Kind::Remove => {
                let same = |held: &Cue| held.tag == cue.tag && held.effect == cue.effect;
                if let Some(at) = self.0.iter().position(same) {
                    self.0.remove(at);
                }
            }
            Kind::Execute => {}
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use winit::keyboard::KeyCode;

    /// The audio after a start: quiet first, then the places of the frame, then its cues, so a
    /// new cue starts where its emitter is drawn.
    #[test]
    fn the_places_of_a_frame_come_before_its_cues() {
        #[derive(Default)]
        struct Written(Sounds, Vec<String>);
        impl Ears for Written {
            fn sounds(&self) -> &Sounds {
                &self.0
            }
            fn quiet(&mut self) {
                self.1.push("quiet".into());
            }
            fn place(&mut self, heard: &Heard) {
                let from: Vec<_> = heard.emitters.keys().collect();
                self.1.push(format!("place {from:?}"));
            }
            fn hear(&mut self, cue: &Cue, id: u64) {
                self.1.push(format!("hear {:?} {id}", cue.kind));
            }
            fn fade(&mut self, id: u64) {
                self.1.push(format!("fade {id}"));
            }
        }
        let heard = Heard {
            listener: Listener::looking([0.0, 0.0, 5.0], [0.0; 3]),
            emitters: std::collections::BTreeMap::from([(7, [1.0, 0.0, 0.0])]),
            seconds: 0.1,
        };
        let mut audio = Written::default();
        let told = |id, kind, is_taken_back| Told {
            id,
            cue: Cue::new("GameplayCue.Some.Thing", "Some", kind).from(7),
            is_taken_back,
        };
        let mut held = Held::default();
        let once = told(1, Kind::Execute, false);
        sound(&mut audio, &mut held, true, Some(&heard), vec![once]);
        assert_eq!(audio.1, ["quiet", "place [7]", "hear Execute 1"]);

        // What never happened fades out, and a loop turns back to what it was.
        let back = [Kind::Execute, Kind::Add].map(|kind| told(1, kind, true));
        audio.1.clear();
        sound(&mut audio, &mut held, false, None, back.to_vec());
        assert_eq!(audio.1, ["fade 1", "fade 1"]);
        audio.1.clear();
        audio.0 = Sounds::new(
            "[[sound]]\ntag = \"GameplayCue.Some.Thing\"\nfile = \"thing.wav\"\n\
             placeholder = \"drone\"\nlooping = true\n",
        )
        .unwrap();
        for (kind, is_taken_back, loops) in [
            (Kind::Add, false, 1),
            (Kind::Remove, false, 0),
            (Kind::Remove, true, 1),
            (Kind::Add, true, 0),
            (Kind::Execute, true, 0),
        ] {
            let told = vec![told(2, kind, is_taken_back)];
            sound(&mut audio, &mut held, false, None, told);
            assert_eq!(held.0.len(), loops);
        }
        assert_eq!(
            audio.1,
            ["hear Add 2", "hear Remove 2", "hear Add 2", "hear Remove 2"]
        );
    }

    /// Thousands of status changes, and the window gets a new title only when it pauses or goes on.
    #[test]
    fn the_title_changes_only_with_its_text() {
        let mut title = Title { shown: Some(NAME) };
        let mut set = vec![];
        for frame in 0..10_000 {
            let paused = (3000..3010).contains(&frame);
            set.extend(title.next(paused));
        }
        assert_eq!(set, [NAME_PAUSED, NAME]);
        assert_eq!(Title::default().next(false), Some(NAME));
    }

    /// Each paused frame, and the first one after, shows its own status: none keeps an old one.
    #[test]
    fn the_status_changes_with_each_paused_frame_and_on_resume() {
        let mut refresh = Refresh::default();
        let short = STATUS / 10;
        assert!(!refresh.due(short, false));
        assert!(refresh.due(STATUS, false));
        assert!(refresh.due(Duration::ZERO, true));
        assert!(refresh.due(Duration::ZERO, true));
        assert!(refresh.due(short, false), "the frame after a pause");
        assert!(!refresh.due(short, false));
    }

    #[test]
    fn a_key_of_the_game_is_never_a_shortcut() {
        use crate::drive::{Drive, tests::project};
        let drive = Drive::new(&project(false));
        let p = PhysicalKey::Code(KeyCode::KeyP);
        let enter = PhysicalKey::Code(KeyCode::Enter);
        assert!(is_free(&drive, p) && is_free(&drive, enter));
        // The project binds K.
        assert!(!is_free(&drive, PhysicalKey::Code(KeyCode::KeyK)));
    }

    /// K held through Enter pushes in the new round at once, without a new press.
    #[test]
    fn a_key_held_through_a_restart_goes_on_in_the_new_round() {
        use crate::drive::{
            Drive,
            tests::{project, show},
        };
        let project = project(false);
        let mut drive = Drive::new(&project);
        let mut player = Player::new(show(project));
        let offset = |player: &Player<crate::project::ProjectShow>| {
            let values = player.game().runtime().values("drift.offset").unwrap();
            values.first().copied().unwrap_or(0.0)
        };
        player.input(drive.key("Key.K", true));
        for _ in 0..5 {
            player.step().unwrap();
        }
        // One by itself and one pushed, at each tick.
        assert_eq!(offset(&player), 10.0);
        again(&mut player, &mut drive);
        assert_eq!(offset(&player), 0.0);
        for _ in 0..5 {
            player.step().unwrap();
        }
        assert_eq!(offset(&player), 10.0, "the new round is pushed too");
    }

    /// Two stand in a burning region before the first click opens the device, and one has left.
    /// The device starts the loop, and stops it when the other leaves.
    #[test]
    fn a_device_that_opens_late_plays_the_loops_held_before() {
        use kepler_audio::{Action, Voices};
        let burn = Cue::new("GameplayCue.Region.Burn", "BurnEffect", Kind::Add);
        let out = Cue {
            kind: Kind::Remove,
            ..burn.clone()
        };
        let hit = Cue::new(
            "GameplayCue.Character.Damage",
            "SimpleDamageEffect",
            Kind::Add,
        );
        let sounds = Sounds::new(
            "[[sound]]\ntag = \"GameplayCue.Region.Burn\"\nfile = \"burn.wav\"\n\
             placeholder = \"drone\"\nlooping = true\n\
             [[sound]]\ntag = \"GameplayCue.Character.Damage\"\nfile = \"hit.wav\"\n\
             placeholder = \"knock\"\n",
        )
        .unwrap();
        let mut held = Held::default();
        for cue in [&burn, &hit, &burn, &out] {
            held.hear(&sounds, cue);
        }
        held.hear(&sounds, &Cue::new("GameplayCue.Unknown", "", Kind::Add));
        assert_eq!(held.0, std::slice::from_ref(&burn));
        // A new device, as `App::open_audio` gives it the held loops.
        let mut voices = Voices::new(sounds.clone());
        let sound = sounds.get(&burn.tag, &burn.effect).unwrap().clone();
        let started: Vec<_> = held.0.iter().filter_map(|cue| voices.cue(cue)).collect();
        assert_eq!(started, [Action::Start(sound.clone())]);
        held.hear(&sounds, &out);
        assert!(held.0.is_empty());
        assert_eq!(voices.cue(&out), Some(Action::Stop(sound)));
        held.hear(&sounds, &out);
    }
}
