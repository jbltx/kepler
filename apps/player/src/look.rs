//! Arena's post effects: the stages that `games/arena/render/post.toml` lists.

use crate::Result;
use kepler_arena::RENDER;
use kepler_render::post::{Passes, Stages};
use kepler_render::{Gpu, Renderer};

/// The stages there are: kepler-render's, and arena's own in `render/stages/`.
pub fn stages() -> Stages {
    Stages::built_in().with_files(
        RENDER
            .iter()
            .filter(|(path, _)| path.starts_with("stages/"))
            .copied(),
    )
}

/// Arena's `post.toml`.
pub fn config() -> &'static str {
    RENDER
        .iter()
        .find(|(path, _)| *path == "post.toml")
        .map_or("", |(_, text)| text)
}

/// The passes of arena's post effects.
///
/// # Errors
/// If `post.toml` or a stage is wrong.
pub fn passes() -> Result<Passes> {
    Ok(stages().pipeline(config())?)
}

/// Turns the post effects on or off. If they can't be on, it says why, and the picture goes on
/// without them. Gives whether they are on.
// A page has no picture without a window, which is all that calls it now.
#[cfg_attr(target_arch = "wasm32", expect(dead_code))]
pub fn set(renderer: &mut Renderer, gpu: &Gpu, on: bool) -> bool {
    let passes = if on {
        match passes() {
            Ok(passes) => Some(passes),
            Err(e) => {
                crate::window::note(&format!("no post effects: {e}"));
                None
            }
        }
    } else {
        None
    };
    if let Err(e) = renderer.set_post(gpu, passes.as_ref()) {
        crate::window::note(&format!("no post effects: {e}"));
    }
    renderer.has_post()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_render::Canvas;

    #[test]
    fn arenas_post_effects_are_valid() {
        let passes = passes().unwrap();
        assert!(!passes.passes.is_empty());
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        assert!(set(&mut renderer, &gpu, true));
        assert!(!set(&mut renderer, &gpu, false));
    }

    #[test]
    fn each_stage_of_arena_has_a_budget() {
        let stages = stages();
        for (name, _) in Stages::list(config()).unwrap() {
            assert!(stages.budget(&name).is_ok(), "{name}");
        }
    }
}
