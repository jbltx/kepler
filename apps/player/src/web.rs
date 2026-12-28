//! The player on a web page. `web/index.html` is that page.

use crate::{
    figure::{self, Characters},
    hashes,
    remap::{self, Remaps},
    window,
};
use wasm_bindgen::prelude::wasm_bindgen;
use web_sys::HtmlCanvasElement;

/// What the page does for us.
#[wasm_bindgen(js_namespace = kepler)]
extern "C" {
    /// What a window has in its title.
    pub fn status(text: &str);
    /// Tells the person why there is nothing more to see.
    pub fn failed(why: &str);
    /// Gives the person a replay file.
    pub fn save(replay: &[u8]);
}

/// Plays arena in a canvas until the page goes away, or a pile with this many bodies. With
/// `figures`, arena's characters are the test model of `kepler-anim`, see `--model`. Without post
/// effects if `post` is false.
#[wasm_bindgen]
pub fn play(canvas: HtmlCanvasElement, bodies: Option<u16>, figures: bool, post: bool) {
    // Without this, a panic would only stop the picture.
    std::panic::set_hook(Box::new(|panic| failed(&panic.to_string())));
    let bodies = bodies.map(|bodies| bodies.min(crate::scene::MOST_BODIES));
    let characters = Some(if figures {
        Characters::test()
    } else {
        Characters::arena()
    });
    if let Err(e) = window::play(bodies, characters, canvas, post) {
        failed(&e.to_string());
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
