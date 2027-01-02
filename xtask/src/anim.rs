//! `cargo xtask anim`: how far each marker of each clip misses its constraint, such as how far a
//! planted foot slides, for each model of a project's figure map. The player's `--marks` measures,
//! and fails if a marker is over its limit.

use crate::{Result, run};
use std::path::Path;

/// The project that `anim` measures if nobody names one.
const PROJECT: &str = "games/arena";

/// `project` is the folder of the project to measure, from the folder `here`, or else [`PROJECT`].
pub fn run(project: Option<&str>, here: Option<&Path>) -> Result {
    let folder = match project {
        Some(project) => {
            here.map_or_else(|| Path::new(project).to_owned(), |here| here.join(project))
        }
        None => Path::new(PROJECT).to_owned(),
    };
    let folder = folder.display().to_string();
    run::show(
        "cargo",
        &[
            "run",
            "-q",
            "--release",
            "-p",
            "kepler-player",
            "--",
            "--marks",
            &folder,
        ],
    )
}
