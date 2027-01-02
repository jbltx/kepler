//! Puts the markers beside arena's models, `games/arena/models/*.glb.markers.json`, into the
//! program, as a browser has no folder to read. `src/figure.rs` includes the list that this writes.

use std::{env, fs, path::Path};

const MODELS: &str = "../../games/arena/models";
const SUFFIX: &str = ".markers.json";

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // Cargo looks at everything inside, so a new file counts too.
    println!("cargo::rerun-if-changed={MODELS}");
    let out = env::var("OUT_DIR").expect("Cargo sets it");
    let entries = match fs::read_dir(MODELS) {
        Ok(entries) => entries,
        Err(why) => {
            println!("cargo::error={MODELS}: {why}");
            std::process::exit(1);
        }
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(SUFFIX))
        .collect();
    // Folders come in another order on each file system.
    names.sort_unstable();
    let lines: String = names
        .iter()
        .map(|name| {
            let glb = name.strip_suffix(SUFFIX).unwrap_or(name);
            format!(
                "({glb:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/{MODELS}/\", {name:?}))),\n"
            )
        })
        .collect();
    let list = format!(
        "/// The model file and the text of each marker file beside it.\npub(super) const MARKERS: &[(&str, &str)] = &[\n{lines}];\n"
    );
    fs::write(Path::new(&out).join("markers.rs"), list).expect("the list");
}
