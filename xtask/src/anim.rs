//! `cargo xtask anim`: how far each marker of each clip misses its constraint, such as how far a
//! planted foot slides, for arena's characters or another model. The player's `--marks` measures,
//! and its tests hold arena's characters to the limits.

use crate::{Result, run};
use std::path::Path;

/// `model` is a GLB file to check instead of arena's hero and goblin, from the folder `here`. The
/// player reads the marker file beside it, `<model>.markers.json`, from the disk.
pub fn run(model: Option<&str>, here: Option<&Path>) -> Result {
    let mut args = vec![
        "run".to_owned(),
        "-q".into(),
        "--release".into(),
        "-p".into(),
        "kepler-player".into(),
        "--".into(),
        "--marks".into(),
    ];
    if let Some(model) = model {
        let path = here.map_or_else(|| Path::new(model).to_owned(), |here| here.join(model));
        args.push("--model".into());
        args.push(path.display().to_string());
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run::show("cargo", &args)
}
