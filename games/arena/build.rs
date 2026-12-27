//! Puts the documents in `entities/` into the program, for where there is no folder to read, such as
//! a browser. `src/setup.rs` includes the list that this writes.

use std::{env, fs, path::Path};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // Cargo looks at everything inside, so a new file counts too.
    println!("cargo::rerun-if-changed=entities");
    let out = env::var("OUT_DIR").expect("Cargo sets it");
    match list(Path::new("entities")) {
        Ok(list) => fs::write(Path::new(&out).join("documents.rs"), list).expect("the list"),
        Err(why) => {
            println!("cargo::error={why}");
            std::process::exit(1);
        }
    }
}

/// The constant `DOCUMENTS`: names and texts, in the order of the names. It holds no absolute path, so it is the
/// same on each machine.
///
/// # Errors
/// For a file that would be left out or can't be read. A game in a folder and one in a browser must
/// not differ without a word.
pub fn list(folder: &Path) -> Result<String, String> {
    let mut names = vec![];
    collect(folder, "", &mut names)?;
    // Folders come in another order on each file system.
    names.sort_unstable();
    let entries = names.iter().map(|name| {
        format!("({name:?}, include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/entities/\", {name:?}))),\n")
    });
    Ok(format!(
        "/// The files in `entities/`, name and text, for where there is no folder to read, such as a browser.\n\
         pub const DOCUMENTS: [(&str, &str); {}] = [\n{}];\n",
        names.len(),
        entries.collect::<String>()
    ))
}

fn collect(folder: &Path, start: &str, names: &mut Vec<String>) -> Result<(), String> {
    let wrong = |why: &dyn std::fmt::Display| format!("{}: {why}", folder.display());
    for entry in fs::read_dir(folder).map_err(|e| wrong(&e))? {
        let entry = entry.map_err(|e| wrong(&e))?;
        let file = entry.file_name().into_string();
        let file = file.map_err(|name| wrong(&format!("{name:?} isn't valid Unicode")))?;
        let name = format!("{start}{file}");
        let kind = entry.file_type().map_err(|e| wrong(&e))?;
        if kind.is_dir() {
            collect(&entry.path(), &format!("{name}/"), names)?;
        } else if !kind.is_file() {
            return Err(wrong(&format!(
                "{file:?} is a link or a device, not a file"
            )));
        } else if is_document(&file) {
            let bytes = fs::read(entry.path()).map_err(|e| wrong(&e))?;
            if let Err(why) = String::from_utf8(bytes) {
                return Err(wrong(&format!("{file:?} isn't UTF-8: {why}")));
            }
            names.push(name);
        } else if !file.starts_with('.') {
            // Those with a dot come from tools, such as `.DS_Store`.
            return Err(wrong(&format!(
                "{file:?} isn't a document: its name must end in .yaml, .yml or .json"
            )));
        }
    }
    Ok(())
}

/// As `kepler_content::Format::of`. A test compares what both take.
fn is_document(name: &str) -> bool {
    let end = name
        .rsplit_once('.')
        .map(|(_, end)| end.to_ascii_lowercase());
    matches!(end.as_deref(), Some("yaml" | "yml" | "json"))
}
