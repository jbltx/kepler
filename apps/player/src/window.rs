#[cfg(not(target_arch = "wasm32"))]
use crate::file;
use crate::{
    Result,
    arena::ArenaShow,
    calm::Calm,
    figure::Characters,
    first::FirstPerson,
    follow::Follow,
    hud::{self, Hud},
    keys,
    orbit::Orbit,
    player::{Owner, Player},
    remap::Remaps,
    scene::Pile,
    settings::{PLATFORM, Settings},
    show::{Controls, Show},
};
use kepler_arena::{DOCUMENTS, Input, SCREENS, Setup};
use kepler_audio::{Audio, Cue, Kind, sound_for};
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
    event::{DeviceEvent, DeviceId, KeyEvent, MouseScrollDelta, StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey, PhysicalKey},
    window::{CursorGrabMode, Window, WindowAttributes, WindowId},
};

/// A file of `games/arena/sounds`, in the program, as a browser has no folder to read.
macro_rules! sound {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../games/arena/sounds/",
                $name
            )),
        )
    };
}

/// How often the status line changes. A person can't read faster, and it isn't free.
const STATUS: Duration = Duration::from_millis(250);
/// The name of the native window. The tick, hash and frame time go in the overlay, not here: on
/// macOS each new title leaks, and the frame time grows with it (#817).
const NAME: &str = "Kepler";
/// The name while paused.
const NAME_PAUSED: &str = "Kepler (paused)";
/// How long to wait before we look again whether somebody can see the window.
const HIDDEN: Duration = Duration::from_millis(100);

/// The real sound files, by the names in `kepler_audio::SOUNDS`. A sound without one plays a
/// placeholder made in code. They were made with Unity AI: the `.unityai.json` beside each says how.
const SOUND_FILES: &kepler_audio::Files = &[
    sound!("fireball-impact.wav"),
    sound!("goblin-claw.wav"),
    sound!("lava-loop.wav"),
    sound!("fireball-cast.wav"),
    sound!("round-won.wav"),
    sound!("round-lost.wav"),
];

/// The graphics card is ready, or there is none.
type Opened = Result<Open>;

/// Plays until somebody closes the window: arena, or a pile with this many bodies. Then it writes a
/// replay, if there is a file for it. Arena's characters are models if there are `characters`.
#[cfg(not(target_arch = "wasm32"))]
pub fn play(
    bodies: Option<u16>,
    characters: Option<Characters>,
    replay: Option<PathBuf>,
    post: bool,
    first_person: bool,
    server: Option<Box<dyn crate::join::Server<Input>>>,
) -> Result {
    let attributes = Window::default_attributes()
        .with_title(NAME)
        .with_inner_size(winit::dpi::LogicalSize::new(1280, 800));
    start(
        bodies,
        characters,
        replay,
        attributes,
        server.map(Owner::Server),
        (post, first_person),
    )
}

/// Plays in a canvas. It returns at once, and the browser calls us from then on. With an `owner`,
/// it shows the run of arena that a host or a server owns. Without post effects if `post` is false.
#[cfg(target_arch = "wasm32")]
pub fn play(
    bodies: Option<u16>,
    characters: Option<Characters>,
    canvas: web_sys::HtmlCanvasElement,
    owner: Option<Owner<Input>>,
    (post, first_person): (bool, bool),
) -> Result {
    let attributes = Window::default_attributes()
        .with_canvas(Some(canvas))
        // Or no key of the browser works, such as the one that loads the page again.
        .with_prevent_default(false);
    start(
        bodies,
        characters,
        None,
        attributes,
        owner,
        (post, first_person),
    )
}

fn start(
    bodies: Option<u16>,
    characters: Option<Characters>,
    replay: Option<PathBuf>,
    attributes: WindowAttributes,
    owner: Option<Owner<Input>>,
    (post, first_person): (bool, bool),
) -> Result {
    if let Some(bodies) = bodies {
        return open(
            Player::new(Pile { bodies }),
            Orbit::new(bodies),
            None,
            (attributes, post),
            vec![],
        );
    }
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS)?);
    let screens = hud::read(&SCREENS, "ui/")?;
    // The keys that the player changed in an earlier run.
    let follow = Follow::with_remaps(&setup, Remaps::kept(&setup));
    let show = ArenaShow::new(setup).with_characters(characters);
    let player = Player::owned(show, owner);
    if first_person {
        let first = FirstPerson::new(follow);
        return open(player, first, replay, (attributes, post), screens);
    }
    open(player, follow, replay, (attributes, post), screens)
}

fn open<S, C>(
    player: Player<S>,
    controls: C,
    replay: Option<PathBuf>,
    (attributes, post): (WindowAttributes, bool),
    screens: Vec<Shown>,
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
    let mut app = App::new(player, controls, attributes, events.create_proxy());
    app.replay = replay;
    app.screens = screens;
    app.post = post;
    #[cfg(target_arch = "wasm32")]
    events.spawn_app(app);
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
    if let Some(focus) = player.picture().focus {
        controls.follow(focus, Duration::MAX);
    }
}

/// Starts a new round, as Enter does. A key held through it goes on in the new round at once.
pub fn again<S: Show>(player: &mut Player<S>, controls: &mut impl Controls<S::Game>) {
    player.restart();
    player.input(controls.held());
    arrive(player, controls);
}

/// Whether a key may be a shortcut of the player, such as P for a pause. A key that the game reads
/// is the game's alone, so a fireball on P never pauses too. The game reads where a key is, and the
/// shortcuts read the letter on it: asking the game about the place is right on any layout.
fn is_free<G: kepler_replay::Game>(controls: &impl Controls<G>, key: PhysicalKey) -> bool {
    match key {
        PhysicalKey::Code(code) => !controls.uses(&keys::key(code)),
        PhysicalKey::Unidentified(_) => true,
    }
}

/// What can hold the pointer: the window, and in the tests one that says yes or no as they like.
trait Pointer {
    fn grab(&self, mode: CursorGrabMode) -> std::result::Result<(), String>;
    fn show_cursor(&self, visible: bool);
}

impl Pointer for Window {
    fn grab(&self, mode: CursorGrabMode) -> std::result::Result<(), String> {
        self.set_cursor_grab(mode).map_err(|e| e.to_string())
    }

    fn show_cursor(&self, visible: bool) {
        self.set_cursor_visible(visible);
    }
}

/// Holds the pointer in the window and hides it, for a look. Gives whether that worked: a page may
/// only ask after a click, and a browser may say no.
fn hold_pointer(window: &impl Pointer) -> bool {
    // X11 can't lock the pointer in place, but it can keep it in the window, and the mouse still
    // moves by as much.
    let held = window
        .grab(CursorGrabMode::Locked)
        .or_else(|_| window.grab(CursorGrabMode::Confined));
    match held {
        Ok(()) => {
            if HIDES_CURSOR {
                window.show_cursor(false);
            }
            true
        }
        Err(e) => {
            note(&format!("can't hold the pointer for a look: {e}"));
            false
        }
    }
}

/// Whether the player hides the cursor while it holds the pointer. A browser hides it itself while
/// the canvas holds the pointer, and shows it again when it lets go on Escape or says no to a
/// request. A hidden cursor of our own would stay hidden over the canvas then, since the page hears
/// of neither.
const HIDES_CURSOR: bool = !cfg!(target_arch = "wasm32");

/// Lets the pointer go, as Escape does.
fn free_pointer(window: &impl Pointer, holds: &mut bool) {
    if std::mem::take(holds) {
        // It fails only where the pointer was never held.
        let _ = window.grab(CursorGrabMode::None);
        if HIDES_CURSOR {
            window.show_cursor(true);
        }
    }
}

/// Turns the controls by a mouse motion of this many pixels, at this many pixels a point. Keeps the
/// game's look inputs in `last` if it gives some: only the last of a frame counts.
fn look<G: kepler_replay::Game>(
    controls: &mut impl Controls<G>,
    last: &mut Vec<G::Input>,
    (x, y): (f64, f64),
    scale: f64,
) {
    let look = controls.look((x / scale) as f32, (y / scale) as f32);
    if !look.is_empty() {
        *last = look;
    }
}

/// Whether the window holds the pointer now. A browser holds it a moment after the request, and
/// lets it go on Escape without a word to the page, so the page asks the browser.
fn is_holding(holds: &mut bool) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        *holds = crate::web::holds_pointer();
    }
    *holds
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
    /// The file for a replay, or for the hashes restored from the server of a joined run, if
    /// somebody named one.
    replay: Option<PathBuf>,
    /// What window to open. `None` once that began.
    attributes: Option<WindowAttributes>,
    /// Of the game, until the window is open.
    screens: Vec<Shown>,
    /// Whether the picture has post effects. `E` changes it, and the preset says which.
    post: bool,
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
    /// Whether to open it at the next input.
    wants_audio: bool,
    /// The loops that play now, so that the device starts them when it opens.
    held: Held,
    /// Whether the window holds the pointer for a look, see [`Controls::is_looking`].
    holds_pointer: bool,
    /// The last look inputs since the last frame. Each one says where the player looks, so only
    /// the last counts, and a fast mouse doesn't fill the replay.
    look: Vec<<S::Game as kepler_replay::Game>::Input>,
    failed: Option<Box<dyn std::error::Error>>,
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
    async fn new(window: Arc<Window>, screens: Vec<Shown>) -> Opened {
        let (gpu, screen) = Screen::new(window.clone(), window.inner_size().into()).await?;
        let renderer = Renderer::new(&gpu, screen.format());
        // The first frame runs the kept preset. A window that doesn't show the menu, such as the
        // pile demo, never opens it.
        let mut settings = Settings::kept(PLATFORM)?;
        if !screens.iter().any(|s| s.name == "Settings") {
            settings = settings.without_menu();
        }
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
    ) -> Result<bool> {
        // This waits for the screen, so look at the time after it.
        let Some(frame) = self.screen.frame(&self.gpu)? else {
            player.rest();
            return Ok(false);
        };
        let elapsed = player.frame(Instant::now())?;
        if let Some(elapsed) = elapsed {
            self.took += elapsed;
            self.frames += 1;
        }
        let picture = player.picture_seen(controls.is_looking());
        if let Some(focus) = picture.focus {
            controls.follow(focus, elapsed.unwrap_or_default());
        }
        let (things, signs) = (&picture.things, &picture.signs);
        self.settings.apply(&mut self.renderer, &self.gpu, post);
        self.renderer.draw_with_figures(
            &self.gpu,
            &frame,
            &controls.view(),
            things,
            signs,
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
            let status = format!("{} | tick {tick} | {hash:016x} | {time}", player.status());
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
            occluders: things,
        };
        let mut values = player.values();
        self.settings.show(&mut values);
        self.hud.crosshair = controls.is_looking();
        self.hud.draw(&self.gpu, &frame, &world, &values, scale);
        self.window.pre_present_notify();
        self.screen.show(&self.gpu, frame);
        Ok(true)
    }
}

impl<S: Show, C: Controls<S::Game>> App<S, C> {
    fn new(
        player: Player<S>,
        controls: C,
        attributes: WindowAttributes,
        proxy: EventLoopProxy<Opened>,
    ) -> Self {
        let mut app = Self {
            player,
            controls,
            replay: None,
            attributes: Some(attributes),
            screens: vec![],
            post: true,
            proxy,
            open: None,
            cursor: None,
            is_command: false,
            calm: Calm::default(),
            audio: Audio::silent(),
            wants_audio: true,
            held: Held::default(),
            holds_pointer: false,
            look: vec![],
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
        match Audio::open(SOUND_FILES) {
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

    /// Plays the cues of the ticks since the last frame.
    fn listen(&mut self) {
        listen(&mut self.player, &mut self.audio, &mut self.held);
    }

    fn open(&mut self, events: &ActiveEventLoop) -> Result {
        let Some(attributes) = self.attributes.take() else {
            return Ok(());
        };
        let window = Arc::new(events.create_window(attributes)?);
        let proxy = self.proxy.clone();
        let screens = std::mem::take(&mut self.screens);
        run(async move {
            // It fails if somebody closed the window meanwhile.
            let _ = proxy.send_event(Open::new(window, screens).await);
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
            WindowEvent::Occluded(true) => self.player.rest(),
            WindowEvent::RedrawRequested => {
                self.player.input(std::mem::take(&mut self.look));
                let drawn = open.draw(&mut self.player, &mut self.controls, self.post)?;
                let window = open.window.clone();
                self.listen();
                if !drawn {
                    events.set_control_flow(ControlFlow::WaitUntil(Instant::now() + HIDDEN));
                } else if !self.player.is_paused() {
                    window.request_redraw();
                }
                return Ok(());
            }
            // We don't hear of a key that goes up now, and the hero would walk on forever.
            WindowEvent::Focused(false) => {
                self.player.input(self.controls.release());
                free_pointer(open.window.as_ref(), &mut self.holds_pointer);
            }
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
                if let (Key::Named(NamedKey::Escape), true) = (logical_key.as_ref(), down)
                    && is_holding(&mut self.holds_pointer)
                {
                    free_pointer(open.window.as_ref(), &mut self.holds_pointer);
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
                    // Arena's documents have other plans for Space and R.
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
                    // A click on the menu is no fireball.
                } else if let (true, MouseButton::Left, true, false) = (
                    state.is_pressed(),
                    button,
                    self.controls.is_looking(),
                    is_holding(&mut self.holds_pointer),
                ) {
                    // The click that holds the pointer is no fireball either.
                    self.holds_pointer = hold_pointer(open.window.as_ref());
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

    /// The mouse moves by this much while the pointer is held for a look, also where a held
    /// pointer moves no more on the screen.
    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        let (DeviceEvent::MouseMotion { delta: (x, y) }, Some(open)) = (event, &self.open) else {
            return;
        };
        if !is_holding(&mut self.holds_pointer) {
            return;
        }
        let scale = open.window.scale_factor();
        look(&mut self.controls, &mut self.look, (x, y), scale);
        open.window.request_redraw();
    }
}

/// Plays the cues of the ticks since the last call. A round that another player started stops the
/// last round's sounds first, as Enter does: no `Remove` of its loops ever comes.
fn listen<S: Show>(player: &mut Player<S>, audio: &mut Audio, held: &mut Held) {
    if player.started_again() {
        audio.quiet();
        *held = Held::default();
    }
    for cue in player.heard() {
        held.hear(&cue);
        audio.hear(&cue);
    }
}

/// The `Add` cues of loops without their `Remove` yet, as [`Audio`] heard them.
#[derive(Default)]
struct Held(Vec<Cue>);

impl Held {
    fn hear(&mut self, cue: &Cue) {
        if !sound_for(&cue.tag, &cue.effect).is_some_and(|sound| sound.looping) {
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
    use kepler_input::Mode;
    use winit::keyboard::KeyCode;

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
        let setup = Setup::from_texts(&DOCUMENTS).unwrap();
        let mut follow = Follow::new(&setup);
        let p = PhysicalKey::Code(KeyCode::KeyP);
        let enter = PhysicalKey::Code(KeyCode::Enter);
        assert!(is_free(&follow, p) && is_free(&follow, enter));
        assert!(!is_free(&follow, PhysicalKey::Code(KeyCode::KeyD)));

        // Fire on P doesn't pause, and walking right on Enter doesn't start again.
        follow
            .remap("Fire", "Mouse.LeftButton", "Key.P", Mode::Report)
            .unwrap();
        follow
            .remap("Move", "Key.D", "Key.Enter", Mode::Report)
            .unwrap();
        assert!(!is_free(&follow, p));
        assert!(!is_free(&follow, enter));
        assert!(is_free(&follow, PhysicalKey::Code(KeyCode::KeyN)));
    }

    /// A window that says yes to these grab modes, and keeps what it was asked.
    #[derive(Default)]
    struct Grabs {
        allows: Vec<CursorGrabMode>,
        asked: std::cell::RefCell<Vec<CursorGrabMode>>,
        shown: std::cell::Cell<Option<bool>>,
    }

    impl Pointer for Grabs {
        fn grab(&self, mode: CursorGrabMode) -> std::result::Result<(), String> {
            self.asked.borrow_mut().push(mode);
            if self.allows.contains(&mode) {
                Ok(())
            } else {
                Err(format!("no {mode:?}"))
            }
        }

        fn show_cursor(&self, visible: bool) {
            self.shown.set(Some(visible));
        }
    }

    /// X11 can't lock the pointer, so the look keeps it in the window instead.
    #[test]
    fn a_window_that_cant_lock_the_pointer_keeps_it_inside() {
        use CursorGrabMode::{Confined, Locked};
        let locks = Grabs {
            allows: vec![Locked, Confined],
            ..Grabs::default()
        };
        assert!(hold_pointer(&locks));
        assert_eq!(*locks.asked.borrow(), [Locked]);
        assert_eq!(locks.shown.get(), Some(false));

        let confines = Grabs {
            allows: vec![Confined],
            ..Grabs::default()
        };
        assert!(hold_pointer(&confines));
        assert_eq!(*confines.asked.borrow(), [Locked, Confined]);
        assert_eq!(confines.shown.get(), Some(false));

        // Then the click was for nothing, and the cursor stays.
        let refuses = Grabs::default();
        assert!(!hold_pointer(&refuses));
        assert_eq!(*refuses.asked.borrow(), [Locked, Confined]);
        assert_eq!(refuses.shown.get(), None);
    }

    /// Escape or losing focus lets go of a held pointer, and does nothing to a free one.
    #[test]
    fn freeing_the_pointer_shows_the_cursor_only_if_it_was_held() {
        let window = Grabs::default();
        let mut holds = false;
        free_pointer(&window, &mut holds);
        assert!(window.asked.borrow().is_empty());
        assert_eq!(window.shown.get(), None);

        holds = true;
        assert!(is_holding(&mut holds));
        free_pointer(&window, &mut holds);
        assert!(!is_holding(&mut holds));
        assert_eq!(*window.asked.borrow(), [CursorGrabMode::None]);
        assert_eq!(window.shown.get(), Some(true));
    }

    /// The motion comes in pixels and turns by points. Only the last look of a frame goes to the
    /// game, and a motion that gives no input keeps the one before.
    #[test]
    fn a_mouse_motion_turns_by_points_and_keeps_the_last_look() {
        let setup = Setup::from_texts(&DOCUMENTS).unwrap();
        let mut first = FirstPerson::new(Follow::new(&setup))
            .with_hook(|look| (look.yaw != 0.0).then_some(Input::Move([look.yaw, look.pitch])));
        let mut last = vec![];
        let turn = 100.0;
        look(&mut first, &mut last, (2.0 * f64::from(turn), 0.0), 2.0);
        let yaw = turn * crate::first::SENSITIVITY;
        assert_eq!(last, [Input::Move([yaw, 0.0])]);
        look(&mut first, &mut last, (f64::from(turn), 0.0), 1.0);
        assert_eq!(last, [Input::Move([2.0 * yaw, 0.0])]);

        // Back to where it looked first: the hook gives nothing, and the last look stays.
        look(&mut first, &mut last, (-2.0 * f64::from(turn), 0.0), 1.0);
        assert_eq!(last, [Input::Move([2.0 * yaw, 0.0])]);

        // Arena's own camera has no look.
        let mut follow = Follow::new(&setup);
        assert!(!follow.is_looking());
        let mut last = vec![];
        look(&mut follow, &mut last, (50.0, 20.0), 1.0);
        assert!(last.is_empty());
    }

    /// Where the hero stands, right and forward.
    fn hero(player: &Player<ArenaShow>) -> [f32; 2] {
        let mut actors = player.game().actors();
        let hero = actors.find(|a| a.is_player).unwrap().position.unwrap();
        [hero.x, -hero.z]
    }

    /// D held through Enter walks the hero right in the new round at once, without a new press.
    #[test]
    fn a_key_held_through_a_restart_goes_on_in_the_new_round() {
        let setup = std::sync::Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let mut follow = Follow::new(&setup);
        let mut player = Player::new(ArenaShow::new(setup.clone()));
        let start = hero(&player);
        player.input(follow.key("Key.D", true));
        for _ in 0..30 {
            player.step().unwrap();
        }
        assert!(hero(&player)[0] > start[0] + 0.5);
        again(&mut player, &mut follow);
        assert_eq!(hero(&player), start);
        for _ in 0..30 {
            player.step().unwrap();
        }
        let [right, forward] = hero(&player);
        assert!(right > start[0] + 0.5, "{right}");
        assert!((forward - start[1]).abs() < 1e-3);

        // It lets go as before.
        assert_eq!(follow.key("Key.D", false), [Input::Move([0.0; 2])]);
        assert!(follow.held().is_empty());
    }

    /// A server that keeps what was sent.
    #[derive(Clone, Default)]
    struct Sent(std::rc::Rc<std::cell::RefCell<Vec<Vec<Input>>>>);

    impl crate::join::Server<Input> for Sent {
        fn send(&mut self, inputs: Vec<Input>, _: Option<u64>) -> Option<u64> {
            self.0.borrow_mut().push(inputs);
            None
        }

        fn newest(&mut self) -> Option<Vec<u8>> {
            None
        }

        fn over(&self) -> Option<String> {
            None
        }
    }

    /// To a server, the walk goes after the restart, so that the new round gets it.
    #[test]
    fn a_joined_player_sends_the_held_keys_after_a_restart() {
        let setup = std::sync::Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let mut follow = Follow::new(&setup);
        let sent = Sent::default();
        let owner = Owner::Server(Box::new(sent.clone()));
        let mut player = Player::owned(ArenaShow::new(setup), Some(owner));
        player.input(follow.key("Key.W", true));
        player.input(follow.key("Key.D", true));
        again(&mut player, &mut follow);
        let walk = [1.0, 1.0];
        let want = [
            vec![Input::Move([0.0, 1.0])],
            vec![Input::Move(walk)],
            vec![Input::Restart],
            vec![Input::Move(walk)],
        ];
        assert_eq!(*sent.0.borrow(), want);

        // Nothing held, nothing more.
        follow.release();
        again(&mut player, &mut follow);
        assert_eq!(sent.0.borrow().len(), want.len() + 1);
        assert_eq!(sent.0.borrow().last(), Some(&vec![Input::Restart]));
    }

    /// A host on the other end of a live run, played by the test.
    #[derive(Clone, Default)]
    struct Wire(std::rc::Rc<std::cell::RefCell<Vec<crate::live::Heard>>>);

    impl crate::live::Link<Input> for Wire {
        fn send(&mut self, _: Vec<Input>) {}

        fn heard(&mut self) -> Vec<crate::live::Heard> {
            self.0.take()
        }

        fn ended(&mut self, _: u64, _: u64, _: &str) {}
    }

    /// The hero stands in the lava when another client of the host starts a new round. The rumble
    /// of the last round stops, though no `Remove` of it ever comes.
    #[test]
    fn a_round_that_another_player_starts_stops_the_last_rounds_loops() {
        use crate::live::Heard;
        use crate::show::Show as _;
        use kepler_replay::Game as _;
        use kepler_replay::live::{Start, Step};
        let setup = std::sync::Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let wire = Wire::default();
        let mut player = Player::live(ArenaShow::new(setup.clone()), Box::new(wire.clone()));
        let mut host = ArenaShow::new(setup).start();
        let start = Start {
            start: 0,
            hash: host.world().hash().unwrap(),
        };
        wire.0.borrow_mut().extend([
            Heard::Text(serde_json::to_string(&start).unwrap()),
            Heard::Bytes(host.world().save().unwrap()),
        ]);
        let (mut audio, mut held) = (Audio::silent(), Held::default());
        let frame = std::time::Duration::from_nanos(1_000_000_000 / 60 + 1);
        let mut tick = |inputs: Vec<Input>, player: &mut Player<ArenaShow>, held: &mut Held| {
            for input in &inputs {
                host.input(input).unwrap();
            }
            let tick = host.world().tick();
            host.tick().unwrap();
            let hash = host.world().hash().unwrap();
            let step = Step { tick, inputs, hash };
            let text = serde_json::to_string(&step).unwrap();
            wire.0.borrow_mut().push(Heard::Text(text));
            player.advance(frame).unwrap();
            listen(player, &mut audio, held);
        };
        let lava = |held: &Held| held.0.iter().any(|cue| cue.tag == "GameplayCue.Lava.Burn");
        let mut burns = false;
        for at in 0..600 {
            let walk = if at % 60 == 0 {
                vec![Input::Move([0.0, -1.0])]
            } else {
                vec![]
            };
            tick(walk, &mut player, &mut held);
            if lava(&held) {
                burns = true;
                break;
            }
        }
        assert!(burns, "the hero never stood in the lava");

        tick(vec![Input::Restart], &mut player, &mut held);
        assert!(!lava(&held), "the last round still rumbles");
    }

    /// Two stand in the lava before the first click opens the device, and one has left. The device
    /// starts the rumble, and stops it when the other leaves.
    #[test]
    fn a_device_that_opens_late_plays_the_loops_held_before() {
        use kepler_audio::{Action, Voices};
        let lava = Cue::new("GameplayCue.Lava.Burn", "LavaBurnEffect", Kind::Add);
        let out = Cue {
            kind: Kind::Remove,
            ..lava.clone()
        };
        let hit = Cue::new(
            "GameplayCue.Character.Damage",
            "SimpleDamageEffect",
            Kind::Add,
        );
        let mut held = Held::default();
        for cue in [&lava, &hit, &lava, &out] {
            held.hear(cue);
        }
        held.hear(&Cue::new("GameplayCue.Unknown", "", Kind::Add));
        assert_eq!(held.0, std::slice::from_ref(&lava));
        // A new device, as `App::open_audio` gives it the held loops.
        let mut voices = Voices::default();
        let sound = sound_for(&lava.tag, &lava.effect).unwrap();
        let started: Vec<_> = held.0.iter().filter_map(|cue| voices.cue(cue)).collect();
        assert_eq!(started, [Action::Start(sound)]);
        held.hear(&out);
        assert!(held.0.is_empty());
        assert_eq!(voices.cue(&out), Some(Action::Stop(sound)));
        held.hear(&out);
    }

    #[test]
    fn each_sound_has_its_wav_file() {
        for sound in &kepler_audio::SOUNDS {
            let file = SOUND_FILES.iter().find(|(name, _)| *name == sound.file);
            let (_, bytes) = file.unwrap_or_else(|| panic!("{}", sound.file));
            assert!(
                bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WAVE",
                "{}",
                sound.file
            );
        }
        assert_eq!(SOUND_FILES.len(), kepler_audio::SOUNDS.len());
    }
}
