//! The player on a web page. `web/index.html` is that page. It plays any project, from the files that
//! the page fetched, and runs the code of its blocks with the browser's own WebAssembly.

use crate::{
    Result,
    drive::Drive,
    figure, hashes,
    join::TAKE,
    live::{Heard, Link},
    look::Look,
    player::Owner,
    presented::Table,
    project::{self, ProjectShow, Scripts},
    window,
};
use kepler_content::Memory;
use kepler_runtime::Input;
use kepler_script::{Engine, Loading, Script};
use kepler_ui::Screen;
use std::{cell::RefCell, collections::BTreeMap, path::Path, rc::Rc};
use wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use web_sys::{BinaryType, CloseEvent, HtmlCanvasElement, MessageEvent, WebSocket};

/// What the page does for us.
#[wasm_bindgen(js_namespace = kepler)]
extern "C" {
    /// What a window has in its title.
    pub fn status(text: &str);
    /// Tells the person why there is nothing more to see.
    pub fn failed(why: &str);
    /// What the keys of the project do now, for the person's role.
    pub fn help(text: &str);
    /// Gives the person a replay file.
    pub fn save(replay: &[u8]);
    /// Gives the person the hashes restored from a server, for `kepler replay check --hashes`.
    #[wasm_bindgen(js_name = saveHashes)]
    pub fn save_hashes(text: &str);
    /// The host ended the live run, or went away, at this tick with this state hash.
    pub fn ended(tick: f64, hash: &str, why: &str);
}

/// The files of a project, which the page fetched: a browser has no folder to read. `kepler build
/// --web` says which files a project needs, and cooks the code of its blocks.
#[wasm_bindgen]
#[derive(Default)]
pub struct ProjectFiles(BTreeMap<String, Vec<u8>>);

#[wasm_bindgen]
impl ProjectFiles {
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the file at `path` in the project, with `/` in between.
    pub fn add(&mut self, path: String, bytes: Vec<u8>) {
        self.0.insert(path, bytes);
    }
}

/// A project that is ready to show.
struct Opened {
    show: ProjectShow,
    controls: Drive,
    screens: Vec<Screen>,
    table: Table,
    look: Look,
}

/// Opens the project in `files`. The browser compiles the code of its blocks meanwhile.
async fn open(files: ProjectFiles) -> Result<Opened> {
    let (files, root) = (Memory::new(files.0)?, Path::new(""));
    let project = project::loaded_in(&files, root)?;
    let code = project::code_in(&files, root, &project)?;
    let scripts = compiled(code).await?;
    let (show, screens, table) =
        project::shown_in(&files, root, project, scripts, project::PROJECT_SEED)?;
    Ok(Opened {
        controls: Drive::new(show.project()),
        look: Look::read_in(&files, root, &show.project().presentation)?,
        show,
        screens,
        table,
    })
}

/// The scripts of `code`, compiled once by the browser. A start can't wait for the browser, so each
/// one takes them again from what is compiled here.
async fn compiled(code: BTreeMap<String, Vec<u8>>) -> Result<Scripts> {
    let engine = Engine::new();
    let mut ready = vec![];
    for (block, bytes) in code {
        let hash = xxhash_rust::xxh3::xxh3_64(&bytes);
        let loading = Script::load(&engine, &bytes);
        loop {
            match loading.clone().poll() {
                Some(Ok(_)) => break,
                Some(Err(e)) => return Err(wrong_code(&block, &e).into()),
                // The browser goes on only when nothing of this program runs.
                None => later().await,
            }
        }
        ready.push((block, loading, hash));
    }
    Ok(Box::new(move || {
        let start = |(block, loading, hash): &(String, Loading, u64)| {
            let script = loading.clone().poll().ok_or("its code isn't compiled")?;
            let script = script.map_err(|e| wrong_code(block, &e))?;
            Ok((block.clone(), (script, *hash)))
        };
        ready.iter().map(start).collect()
    }))
}

fn wrong_code(block: &str, why: &kepler_script::Error) -> String {
    format!("the code of the block `{block}`: {why}")
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = setTimeout)]
    fn set_timeout(then: &js_sys::Function, milliseconds: i32);
}

/// Gives the browser a turn.
async fn later() {
    let turn = js_sys::Promise::new(&mut |done, _| set_timeout(&done, 0));
    // It only ever resolves.
    let _ = wasm_bindgen_futures::JsFuture::from(turn).await;
}

/// Runs `future`, and tells the person if it fails.
fn start(future: impl Future<Output = Result> + 'static) {
    // Without this, a panic would only stop the picture.
    std::panic::set_hook(Box::new(|panic| failed(&panic.to_string())));
    wasm_bindgen_futures::spawn_local(async move {
        if let Err(e) = future.await {
            failed(&e.to_string());
        }
    });
}

fn show(
    opened: Opened,
    canvas: HtmlCanvasElement,
    owner: Option<Owner<crate::project::Played>>,
    post: bool,
) -> Result {
    window::play_project(
        (opened.show, opened.controls),
        (opened.screens, opened.table),
        (opened.look, post),
        canvas,
        owner,
    )
}

/// Plays the project in `files` in a canvas until the page goes away. Without post effects if `post`
/// is false.
#[wasm_bindgen]
pub fn play(canvas: HtmlCanvasElement, files: ProjectFiles, post: bool) {
    start(async move { show(open(files).await?, canvas, None, post) });
}

/// Plays a pile with this many bodies, without a project.
#[wasm_bindgen]
pub fn pile(canvas: HtmlCanvasElement, bodies: u16, post: bool) {
    let bodies = bodies.min(crate::scene::MOST_BODIES);
    start(async move { window::play_pile(bodies, canvas, post) });
}

/// Plays in the run of the project in `files` that the host at `url` owns, such as
/// `ws://localhost:8114/live` of `kepler play <project> --hub`, with the role that the host gives.
/// Without post effects if `post` is false.
#[wasm_bindgen]
pub fn live(canvas: HtmlCanvasElement, files: ProjectFiles, url: String, post: bool) {
    start(async move {
        // Before the socket, so that the steps of the host don't pile up meanwhile.
        let opened = open(files).await?;
        let socket =
            Socket::open(&url).map_err(|e| format!("can't reach the host at {url}: {e:?}"))?;
        show(opened, canvas, Some(Owner::Host(Box::new(socket))), post)
    });
}

/// Joins the run of the project in `files` that a server has at `url`, such as
/// `https://127.0.0.1:4433` of `kepler serve-game <project>`, whose certificate has the SHA-256
/// `hash` in hex. It shows the server's run, with the role that the server gives. Without post
/// effects if `post` is false.
#[wasm_bindgen]
pub fn join(canvas: HtmlCanvasElement, files: ProjectFiles, url: String, hash: String, post: bool) {
    start(async move {
        let hash = crate::join::certificate_hash(&hash)?;
        let opened = open(files).await?;
        status("Kepler | joining the server");
        let connection = kepler_wire::browser::connect(&url, hash)
            .await
            .map_err(|e| format!("can't join the server at {url}: {e:?}"))?;
        let remote = crate::join::Remote::take_seat(connection)?;
        show(opened, canvas, Some(Owner::Server(Box::new(remote))), post)
    });
}

/// A WebSocket to the host. The browser calls the closures between two frames.
struct Socket {
    socket: WebSocket,
    heard: Rc<RefCell<Vec<Heard>>>,
    _closures: [Closure<dyn FnMut(web_sys::Event)>; 3],
}

impl Socket {
    fn open(url: &str) -> std::result::Result<Self, JsValue> {
        let socket = WebSocket::new(url)?;
        socket.set_binary_type(BinaryType::Arraybuffer);
        let heard = Rc::new(RefCell::new(vec![]));
        let to = Rc::clone(&heard);
        let message = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
            let Ok(event) = event.dyn_into::<MessageEvent>() else {
                return;
            };
            let data = event.data();
            let heard = match data.as_string() {
                Some(text) => Heard::Text(text),
                None => Heard::Bytes(js_sys::Uint8Array::new(&data).to_vec()),
            };
            to.borrow_mut().push(heard);
        });
        let to = Rc::clone(&heard);
        let close = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
            let why = match event.dyn_into::<CloseEvent>() {
                Ok(event) if event.was_clean() => "the host ended the run".to_owned(),
                _ => "the connection to the host broke".to_owned(),
            };
            to.borrow_mut().push(Heard::Closed(why));
        });
        let asks = socket.clone();
        let open = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
            let _ = asks.send_with_str(&format!("{TAKE}person"));
        });
        socket.set_onopen(Some(open.as_ref().unchecked_ref()));
        socket.set_onmessage(Some(message.as_ref().unchecked_ref()));
        socket.set_onclose(Some(close.as_ref().unchecked_ref()));
        Ok(Self {
            socket,
            heard,
            _closures: [message, close, open],
        })
    }
}

impl Link<Input> for Socket {
    fn send(&mut self, inputs: Vec<Input>) {
        // Before the socket is open, and after it closed, a key does nothing.
        if self.socket.ready_state() == WebSocket::OPEN {
            let text = serde_json::to_string(&inputs).expect("inputs are JSON");
            let _ = self.socket.send_with_str(&text);
        }
    }

    fn heard(&mut self) -> Vec<Heard> {
        self.heard.take()
    }

    fn ended(&mut self, tick: u64, hash: u64, why: &str) {
        #[allow(clippy::cast_precision_loss)] // A run of 2^53 ticks lasts 4 million years.
        ended(tick as f64, &format!("{hash:016x}"), why);
    }
}

/// As `kepler-player <project> --hashes --script`, for the project in `files` and the text of a
/// `script`. It needs no page.
///
/// # Errors
/// What is wrong with the project or the script.
#[wasm_bindgen]
pub async fn hashes(
    files: ProjectFiles,
    script: Option<String>,
    ticks: u32,
) -> std::result::Result<Vec<u64>, JsValue> {
    let played = async {
        let opened = open(files).await?;
        let presses = script.as_deref().map(crate::script::parse).transpose()?;
        let presses = presses.unwrap_or_default();
        hashes::pressed(opened.show, opened.controls, &presses, ticks.into())
    };
    played.await.map_err(|e| JsValue::from_str(&e.to_string()))
}

/// As `kepler-player --bodies --hashes`. It needs no page.
#[wasm_bindgen(js_name = pileHashes)]
pub fn pile_hashes(bodies: u16, ticks: u32) -> Vec<u64> {
    hashes::pile(bodies, ticks.into()).expect("a game without NaN")
}

/// As `kepler-player --figure`. It needs no page.
#[wasm_bindgen]
pub fn figure(ticks: u32) -> Vec<u64> {
    figure::digests(ticks.into())
}

/// As `kepler-player <project> --bench`, in this browser: the first line is `fits` or `over`, then the
/// table. The page of `run.mjs bench` calls it.
#[wasm_bindgen]
pub async fn bench(files: ProjectFiles) -> String {
    match measure(files).await {
        Ok((table, true)) => format!("fits\n{table}"),
        Ok((table, false)) => format!("over\n{table}"),
        Err(e) => format!("over\n{e}\n"),
    }
}

async fn measure(files: ProjectFiles) -> Result<(String, bool)> {
    use crate::bench::{self, Bench};
    use web_time::Instant;
    let gpu = kepler_render::Gpu::new().await?;
    let opened = open(files).await?;
    let cases = bench::cases_of(&opened.look)?;
    let mut drawn = Bench::played(&gpu, opened.show, opened.controls)?;
    let mut times = vec![f64::MAX; cases.len()];
    let warm = Instant::now();
    while warm.elapsed().as_secs_f64() < bench::WARM_UP {
        drawn.draw(&gpu)?;
        done(&gpu).await;
    }
    for _ in 0..bench::TRIES {
        for (case, best) in cases.iter().zip(&mut times) {
            drawn.set(&gpu, case)?;
            for _ in 0..5 {
                drawn.draw(&gpu)?;
            }
            done(&gpu).await;
            let start = Instant::now();
            for _ in 0..bench::FRAMES {
                drawn.draw(&gpu)?;
            }
            done(&gpu).await;
            let each = start.elapsed().as_secs_f64() * 1000.0 / f64::from(bench::FRAMES);
            *best = best.min(each);
        }
    }
    // A browser keeps the name of the graphics card to itself.
    let name = gpu.name();
    let name = if name.is_empty() { "WebGPU" } else { &name };
    Ok(bench::verdict(&cases, &times, name))
}

/// Until the graphics card did all that was sent to it.
async fn done(gpu: &kepler_render::Gpu) {
    use std::sync::{Arc, Mutex};
    use std::task::{Poll, Waker};
    let state: Arc<Mutex<(bool, Option<Waker>)>> = Arc::default();
    let told = state.clone();
    gpu.queue().on_submitted_work_done(move || {
        let mut state = told
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.0 = true;
        if let Some(waker) = state.1.take() {
            waker.wake();
        }
    });
    std::future::poll_fn(|context| {
        let mut state = state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.0 {
            Poll::Ready(())
        } else {
            state.1 = Some(context.waker().clone());
            Poll::Pending
        }
    })
    .await;
}
