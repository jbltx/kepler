//! The player on a web page. `web/index.html` is that page.

use crate::{
    bubbles,
    figure::{self, Characters},
    hashes,
    live::{Heard, Link},
    player::Owner,
    remap::{self, Remaps},
    window,
};
use kepler_arena::Input;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, closure::Closure, prelude::wasm_bindgen};
use web_sys::{BinaryType, CloseEvent, HtmlCanvasElement, MessageEvent, WebSocket};

/// What the page does for us.
#[wasm_bindgen(js_namespace = kepler)]
extern "C" {
    /// What a window has in its title.
    pub fn status(text: &str);
    /// Tells the person why there is nothing more to see.
    pub fn failed(why: &str);
    /// Gives the person a replay file.
    pub fn save(replay: &[u8]);
    /// Gives the person the hashes restored from a server, for `kepler replay check --hashes`.
    #[wasm_bindgen(js_name = saveHashes)]
    pub fn save_hashes(text: &str);
    /// The host ended the live run, or went away, at this tick with this state hash.
    pub fn ended(tick: f64, hash: &str, why: &str);
    /// Whether the canvas holds the pointer for a look. Escape lets it go without an event.
    #[wasm_bindgen(js_name = holdsPointer)]
    pub fn holds_pointer() -> bool;
}

/// Plays arena in a canvas until the page goes away, or a pile with this many bodies. With
/// `figures`, arena's characters are the test model of `kepler-anim`, see `--model`. Without post
/// effects if `post` is false. With `first`, arena is seen from the hero's eyes.
#[wasm_bindgen]
pub fn play(
    canvas: HtmlCanvasElement,
    bodies: Option<u16>,
    figures: bool,
    post: bool,
    first: bool,
) {
    // Without this, a panic would only stop the picture.
    std::panic::set_hook(Box::new(|panic| failed(&panic.to_string())));
    let bodies = bodies.map(|bodies| bodies.min(crate::scene::MOST_BODIES));
    let characters = Some(if figures {
        Characters::test()
    } else {
        Characters::arena()
    });
    if let Err(e) = window::play(bodies, characters, canvas, None, (post, first)) {
        failed(&e.to_string());
    }
}

/// Plays the hero in the run of arena that the host at `url` owns, such as
/// `ws://localhost:8114/live` of `kepler play arena --hub`. Without post effects if `post` is false.
#[wasm_bindgen]
pub fn live(canvas: HtmlCanvasElement, url: &str, figures: bool, post: bool, first: bool) {
    std::panic::set_hook(Box::new(|panic| failed(&panic.to_string())));
    let characters = Some(if figures {
        Characters::test()
    } else {
        Characters::arena()
    });
    let played = Socket::open(url)
        .map_err(|e| format!("can't reach the host at {url}: {e:?}").into())
        .and_then(|socket| {
            let owner = Owner::Host(Box::new(socket));
            window::play(None, characters, canvas, Some(owner), (post, first))
        });
    if let Err(e) = played {
        failed(&e.to_string());
    }
}

/// Joins the arena that a server runs at `url`, such as `https://127.0.0.1:4433` of
/// `kepler serve-game`, whose certificate has the SHA-256 `hash` in hex. It shows the server's run.
/// Without post effects if `post` is false.
#[wasm_bindgen]
pub fn join(
    canvas: HtmlCanvasElement,
    url: String,
    hash: &str,
    figures: bool,
    post: bool,
    first: bool,
) {
    std::panic::set_hook(Box::new(|panic| failed(&panic.to_string())));
    let characters = Some(if figures {
        Characters::test()
    } else {
        Characters::arena()
    });
    let hash = match crate::join::certificate_hash(hash) {
        Ok(hash) => hash,
        Err(why) => return failed(&why),
    };
    status("Kepler | joining the server");
    wasm_bindgen_futures::spawn_local(async move {
        let played = match kepler_wire::browser::connect(&url, hash).await {
            Ok(connection) => crate::join::Remote::join(connection).and_then(|remote| {
                let owner = Owner::Server(Box::new(remote));
                window::play(None, characters, canvas, Some(owner), (post, first))
            }),
            Err(e) => Err(format!("can't join the server at {url}: {e:?}").into()),
        };
        if let Err(e) = played {
            failed(&e.to_string());
        }
    });
}

/// A WebSocket to the host. The browser calls the closures between two frames.
struct Socket {
    socket: WebSocket,
    heard: Rc<RefCell<Vec<Heard>>>,
    _closures: [Closure<dyn FnMut(web_sys::Event)>; 2],
}

impl Socket {
    fn open(url: &str) -> Result<Self, wasm_bindgen::JsValue> {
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
        socket.set_onmessage(Some(message.as_ref().unchecked_ref()));
        socket.set_onclose(Some(close.as_ref().unchecked_ref()));
        Ok(Self {
            socket,
            heard,
            _closures: [message, close],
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

/// As `kepler-player --key`, or `--reset-keys` for `reset`. The browser keeps the keys for the next
/// visits. Says what changed, or why nothing did.
#[wasm_bindgen]
pub fn keys(change: &str) -> String {
    let setup =
        kepler_arena::Setup::from_texts(&kepler_arena::DOCUMENTS).expect("arena's documents");
    let mut remaps = Remaps::kept(&setup);
    let said = if change == "reset" {
        remaps
            .reset()
            .map(|()| "arena has the keys of its documents again".into())
    } else {
        remap::change(&mut remaps, change)
    };
    said.unwrap_or_else(|e| e.to_string())
}

/// As `kepler-player --hashes`. It needs no page.
#[wasm_bindgen]
pub fn hashes(bodies: Option<u16>, ticks: u32) -> Vec<u64> {
    hashes::hashes(bodies, ticks.into()).expect("a game without NaN")
}

/// As `kepler-player --figure`. It needs no page.
#[wasm_bindgen]
pub fn figure(ticks: u32) -> Vec<u64> {
    figure::digests(ticks.into())
}

/// As `kepler-player --bubble`, all ticks in one list. It needs no page.
#[wasm_bindgen]
pub fn bubble(ticks: u32) -> Vec<f32> {
    bubbles::track(ticks.into()).expect("arena's documents")
}

/// A replay of the same run of arena. `kepler replay check` plays it natively.
#[wasm_bindgen]
pub fn replay(ticks: u32) -> Vec<u8> {
    hashes::replay(ticks.into()).expect("a game without NaN")
}

/// Plays a replay of arena again, such as one that `kepler-player` wrote, and says whether it is the
/// same run, with its state hash at the end. `kepler replay check` says the same natively.
#[wasm_bindgen]
pub fn check(replay: &[u8]) -> String {
    hashes::check(replay).unwrap_or_else(|e| format!("not the same run: {e}"))
}

/// As `kepler-player --bench`, in this browser: the first line is `fits` or `over`, then the
/// table. The page of `run.mjs bench` calls it.
#[wasm_bindgen]
pub async fn bench() -> String {
    match measure().await {
        Ok((table, true)) => format!("fits\n{table}"),
        Ok((table, false)) => format!("over\n{table}"),
        Err(e) => format!("over\n{e}\n"),
    }
}

async fn measure() -> crate::Result<(String, bool)> {
    use crate::bench::{self, Bench};
    use web_time::Instant;
    let gpu = kepler_render::Gpu::new().await?;
    let cases = bench::cases()?;
    let mut drawn = Bench::new(&gpu)?;
    let mut times = vec![f64::MAX; cases.len()];
    let warm = Instant::now();
    while warm.elapsed().as_secs_f64() < bench::WARM_UP {
        drawn.draw(&gpu);
        done(&gpu).await;
    }
    for _ in 0..bench::TRIES {
        for (case, best) in cases.iter().zip(&mut times) {
            drawn.set(&gpu, case)?;
            for _ in 0..5 {
                drawn.draw(&gpu);
            }
            done(&gpu).await;
            let start = Instant::now();
            for _ in 0..bench::FRAMES {
                drawn.draw(&gpu);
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
