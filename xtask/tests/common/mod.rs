//! What several tests share.

use std::{fs, path::Path, process::Command};

/// Writes a small program.
pub fn program(path: &Path, text: &str) {
    let source = path.with_extension("source");
    fs::write(&source, text).unwrap();
    copy_program(&source, path);
    fs::remove_file(source).unwrap();
}

/// Another process does the copy. If this one had the file open, a program that another test
/// starts at that moment would inherit it, and Linux doesn't run a file that is open for writing.
pub fn copy_program(from: &Path, to: &Path) {
    let copy = Command::new("install")
        .args(["-m", "755"])
        .args([from, to])
        .status();
    assert!(copy.unwrap().success(), "{}", to.display());
}
