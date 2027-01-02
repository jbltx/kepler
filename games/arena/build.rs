//! Puts the documents in `legacy/entities/`, the screens in `legacy/ui/` and the look in `render/` into the program, for where there is no
//! folder to read, such as a browser. `src/setup.rs` includes the lists that this writes.

use std::{env, fs, path::Path};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // Cargo looks at everything inside, so a new file counts too.
    let out = env::var("OUT_DIR").expect("Cargo sets it");
    for (folder, constant, file) in [
        ("legacy/entities", "DOCUMENTS", "documents.rs"),
        ("legacy/ui", "SCREENS", "screens.rs"),
        ("render", "RENDER", "render.rs"),
    ] {
        println!("cargo::rerun-if-changed={folder}");
        match list(Path::new(folder), folder, constant) {
            Ok(list) => fs::write(Path::new(&out).join(file), list).expect("the list"),
            Err(why) => {
                println!("cargo::error={why}");
                std::process::exit(1);
            }
        }
    }
}

/// The constant `constant`: names and texts of the files in `folder`, in the order of the names.
/// `inside` is the place of the folder in this crate. It holds no absolute path, so it is the same
/// on each machine.
///
/// # Errors
/// For a file that would be left out or can't be read. A game in a folder and one in a browser must
/// not differ without a word.
pub fn list(folder: &Path, inside: &str, constant: &str) -> Result<String, String> {
    let mut names = vec![];
    // The look is TOML and WGSL for the renderer, the rest documents.
    let kinds: &[&str] = if inside == "render" {
        &["toml", "wgsl"]
    } else {
        &["yaml", "yml", "json"]
    };
    collect(folder, "", kinds, &mut names)?;
    // Folders come in another order on each file system.
    names.sort_unstable();
    let entries = names.iter().map(|name| {
        format!("({name:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/{inside}/\", {name:?}))),\n")
    });
    Ok(format!(
        "/// The files in `{inside}/`, name and text, for where there is no folder to read, such as a browser.\n\
         pub const {constant}: [(&str, &str); {}] = [\n{}];\n",
        names.len(),
        entries.collect::<String>()
    ))
}

fn collect(
    folder: &Path,
    start: &str,
    kinds: &[&str],
    names: &mut Vec<String>,
) -> Result<(), String> {
    let wrong = |why: &dyn std::fmt::Display| format!("{}: {why}", folder.display());
    for entry in fs::read_dir(folder).map_err(|e| wrong(&e))? {
        let entry = entry.map_err(|e| wrong(&e))?;
        let file = entry.file_name().into_string();
        let file = file.map_err(|name| wrong(&format!("{name:?} isn't valid Unicode")))?;
        let name = format!("{start}{file}");
        let kind = entry.file_type().map_err(|e| wrong(&e))?;
        if kind.is_dir() {
            collect(&entry.path(), &format!("{name}/"), kinds, names)?;
        } else if !kind.is_file() {
            return Err(wrong(&format!(
                "{file:?} is a link or a device, not a file"
            )));
        } else if is_kind(&file, kinds) {
            let bytes = fs::read(entry.path()).map_err(|e| wrong(&e))?;
            if let Err(why) = String::from_utf8(bytes) {
                return Err(wrong(&format!("{file:?} isn't UTF-8: {why}")));
            }
            names.push(name);
        } else if !file.starts_with('.') {
            // Those with a dot come from tools, such as `.DS_Store`.
            return Err(wrong(&format!(
                "{file:?} isn't a document: its name must end in .{}",
                kinds.join(", .")
            )));
        }
    }
    Ok(())
}

/// For documents, as `kepler_content::Format::of`. A test compares what both take.
fn is_kind(name: &str, kinds: &[&str]) -> bool {
    let end = name
        .rsplit_once('.')
        .map(|(_, end)| end.to_ascii_lowercase());
    end.is_some_and(|end| kinds.contains(&end.as_str()))
}
