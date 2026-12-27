//! Reads the documents of a folder.

use crate::read::{Format, MAX_TEXT};
use crate::report::Problems;
use crate::{Load, Report, check, load};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

/// Checks every `.json`, `.yaml` and `.yml` file in a folder and in the folders inside it, in the
/// order of their names. Each report names its file relative to the folder, with `/` in between.
///
/// Symbolic links are skipped, because they can lead out of the folder or in a circle.
///
/// # Errors
/// If a file or a folder can't be read. A file that can be read but is wrong has a report instead.
pub fn check_folder(folder: &Path) -> io::Result<Vec<Report>> {
    let mut reports = Vec::new();
    // Not a recursive function, so that the depth of the folders doesn't matter.
    let mut names = vec![String::new()];
    while let Some(name) = names.pop() {
        let path = folder.join(&name);
        if name.is_empty() || path.is_dir() {
            let mut inside = Vec::new();
            for entry in fs::read_dir(&path)? {
                let entry = entry?;
                // Without a readable name, nobody could find the file in a report.
                let Ok(file) = entry.file_name().into_string() else {
                    let message = "a file name isn't valid Unicode";
                    return Err(io::Error::new(io::ErrorKind::InvalidData, message));
                };
                let kind = entry.file_type()?;
                if kind.is_dir() || kind.is_file() && Format::of(&file).is_some() {
                    let start = if name.is_empty() { "" } else { "/" };
                    inside.push(format!("{name}{start}{file}"));
                }
            }
            inside.sort_unstable_by(|a, b| b.cmp(a));
            names.append(&mut inside);
        } else if let Some(format) = Format::of(&name) {
            let mut bytes = Vec::new();
            // One byte more than allowed is enough to see that it's too long.
            File::open(&path)?
                .take(MAX_TEXT as u64 + 1)
                .read_to_end(&mut bytes)?;
            reports.push(if bytes.len() > MAX_TEXT {
                refused(&name, "limit", format!("has more than {MAX_TEXT} bytes"))
            } else {
                match std::str::from_utf8(&bytes) {
                    Ok(text) => check(&name, text, format),
                    Err(error) => refused(&name, "syntax", format!("isn't UTF-8: {error}")),
                }
            });
        }
    }
    Ok(reports)
}

/// Loads a game from the documents of a folder, which [`check_folder`] reads.
///
/// # Errors
/// If a file or a folder can't be read.
pub fn load_folder(folder: &Path) -> io::Result<Load> {
    Ok(load(check_folder(folder)?))
}

fn refused(name: &str, rule: &'static str, message: String) -> Report {
    let mut problems = Problems::new(name);
    problems.add("", rule, message);
    Report::new(Vec::new(), vec![None], problems, Problems::new(name))
}
