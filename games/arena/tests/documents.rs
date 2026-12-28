//! What the build script puts into the program.

use std::fs;
use std::path::{Path, PathBuf};

#[path = "../build.rs"]
#[allow(dead_code)] // its `main`
mod build;

/// An empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(folder.join("deep")).unwrap();
    folder
}

fn names(list: &str) -> Vec<&str> {
    let lines = list.lines().filter_map(|line| line.strip_prefix("(\""));
    lines.map(|line| line.split('"').next().unwrap()).collect()
}

#[test]
fn it_lists_each_document_by_name() {
    let folder = folder("documents-listed");
    for name in ["b.yaml", "a.yml", "deep/z.JSON", "c.json", ".DS_Store"] {
        fs::write(folder.join(name), "{}").unwrap();
    }
    let list = build::list(&folder, "entities", "DOCUMENTS").unwrap();
    assert_eq!(names(&list), ["a.yml", "b.yaml", "c.json", "deep/z.JSON"]);
    assert!(list.contains("[(&str, &str); 4]"), "{list}");
    assert!(!list.contains(env!("CARGO_MANIFEST_DIR")), "{list}");
    let ui = build::list(&folder, "ui", "SCREENS").unwrap();
    assert!(
        ui.contains("pub const SCREENS") && ui.contains("\"/ui/\""),
        "{ui}"
    );
}

#[test]
fn the_look_is_toml_and_wgsl() {
    let folder = folder("look-listed");
    for name in ["post.toml", "deep/a.wgsl"] {
        fs::write(folder.join(name), "").unwrap();
    }
    let list = build::list(&folder, "render", "RENDER").unwrap();
    assert_eq!(names(&list), ["deep/a.wgsl", "post.toml"]);
    fs::write(folder.join("hud.json"), "{}").unwrap();
    let why = build::list(&folder, "render", "RENDER").unwrap_err();
    assert!(why.contains("must end in .toml, .wgsl"), "{why}");
}

#[test]
fn it_refuses_what_it_would_leave_out() {
    let refused = |name: &str, bytes: &[u8]| {
        let folder = folder("documents-refused");
        fs::write(folder.join(name), bytes).unwrap();
        build::list(&folder, "entities", "DOCUMENTS").unwrap_err()
    };
    let why = refused("deep/lava.yaml.txt", b"");
    assert!(
        why.contains("deep") && why.contains("\"lava.yaml.txt\" isn't a document"),
        "{why}"
    );
    let why = refused("lava.yaml", b"name: \xff");
    assert!(why.contains("\"lava.yaml\" isn't UTF-8"), "{why}");
}

#[cfg(unix)]
#[test]
fn it_refuses_a_link() {
    let folder = folder("documents-link");
    fs::write(folder.join("lava.yaml"), "").unwrap();
    std::os::unix::fs::symlink("lava.yaml", folder.join("link.yaml")).unwrap();
    let why = build::list(&folder, "entities", "DOCUMENTS").unwrap_err();
    assert!(why.contains("\"link.yaml\" is a link"), "{why}");
}
