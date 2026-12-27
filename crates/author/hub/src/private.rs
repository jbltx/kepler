//! Files that only the user can read, and the secrets in them.
//!
//! A hub writes down where it listens, together with two secrets. A program shows the token, so the
//! hub knows that it runs for the same user. The hub answers with the proof, so the program knows
//! that it found the hub, and not something else that got the port after a crash. Both are new each
//! time that a hub starts, so an old token opens nothing.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};

use serde::{Deserialize, Serialize};

pub(crate) const ADDRESS: &str = ".kepler/local/address.json";

/// Not `Debug`, so that no message can show it by accident.
#[derive(Serialize, Deserialize)]
pub(crate) struct Address {
    pub port: u16,
    pub token: String,
    pub proof: String,
}

/// 128 random bits, as 32 letters and digits.
pub(crate) fn secret() -> io::Result<String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Compares secrets. The time that it takes doesn't say how much of a guess is right.
pub(crate) fn is_same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |all, (a, b)| all | (a ^ b)) == 0
}

/// Writes a file that other users can't read. Whoever reads it sees the old or the new one, never
/// half of one.
///
/// On Windows it has the rights of its folder. Those keep other users out of a user's own folders.
///
/// # Errors
/// If the disk fails.
pub fn write_private(file: &Path, bytes: &[u8]) -> io::Result<()> {
    // Another name for each writer, and never an old file, which could be open to others.
    let new = file.with_extension(format!("{}.new", secret()?));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options
        .open(&new)
        .and_then(|mut open| open.write_all(bytes))
        .and_then(|()| fs::rename(&new, file));
    if written.is_err() {
        let _ = fs::remove_file(&new);
    }
    written
}
