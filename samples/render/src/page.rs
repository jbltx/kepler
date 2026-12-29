//! The samples on a web page. `web/index.html` is that page. These live in the program, not in
//! the library, so that the linker keeps them.

use kepler_render_samples::web::failed;
use kepler_render_samples::{bench, samples, window};
use wasm_bindgen::prelude::wasm_bindgen;
use web_sys::HtmlCanvasElement;

/// One line for each sample, in the order of the gallery: its name, title and what it shows,
/// with a tab between them.
#[wasm_bindgen]
#[must_use]
pub fn list() -> String {
    samples::all()
        .iter()
        .map(|s| format!("{}\t{}\t{}\n", s.name, s.title, s.about))
        .collect()
}

/// Shows the sample `name` in `canvas` until the page goes away.
#[wasm_bindgen]
pub fn show(canvas: HtmlCanvasElement, name: &str) {
    // Without this, a panic would only stop the picture.
    std::panic::set_hook(Box::new(|panic| failed(&panic.to_string())));
    let shown = samples::find(name)
        .map_err(Into::into)
        .and_then(|sample| window::show(sample, canvas));
    if let Err(e) = shown {
        failed(&e.to_string());
    }
}

/// As `kepler-render-samples --bench`, in this browser, for one sample or all: the first line is
/// `fits` or `over`, then the table. The page of `run.mjs bench` calls it.
#[wasm_bindgen]
pub async fn measure(name: Option<String>) -> String {
    match measured(name.as_deref()).await {
        Ok((table, true)) => format!("fits\n{table}"),
        Ok((table, false)) => format!("over\n{table}"),
        Err(e) => format!("over\n{e}\n"),
    }
}

async fn measured(name: Option<&str>) -> kepler_render_samples::Result<(String, bool)> {
    use web_time::Instant;
    let gpu = kepler_render::Gpu::new().await?;
    let (samples, cases) = bench::cases(name)?;
    let mut drawn = bench::Bench::new(&gpu, bench::SIZE);
    let mut times = vec![f64::MAX; cases.len()];
    let warm = Instant::now();
    while warm.elapsed().as_secs_f64() < bench::WARM_UP {
        drawn.draw(&gpu, &samples);
        done(&gpu).await;
    }
    for _ in 0..bench::TRIES {
        for (case, best) in cases.iter().zip(&mut times) {
            drawn.set(&gpu, &samples, case)?;
            for _ in 0..3 {
                drawn.draw(&gpu, &samples);
            }
            done(&gpu).await;
            let start = Instant::now();
            for _ in 0..bench::FRAMES {
                drawn.draw(&gpu, &samples);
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
