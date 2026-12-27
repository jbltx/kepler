//! Programs that we download, each with a pinned hash.

use std::{
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use sha2::{Digest, Sha256};

use crate::{Result, run};

/// Jolt is C++, so building it for wasm32 needs a C++ compiler with a wasm32 standard library.
const VERSION: &str = "34.0";

/// From the release page. A new version needs new ones.
fn sha256(host: &str) -> Option<&'static str> {
    Some(match host {
        "arm64-linux" => "f7e243dff54d60bcc576e94d6166b69f410f2500ae4a9ceef34315be10e77971",
        "arm64-macos" => "9c59398106b417f8f14913380fdf0097a8cc0ff4af9eb3ce0065a859e88d49e9",
        "x86_64-linux" => "b761e3a0721dbae9c09a0059e5fdb2bf917d1b4a8a7b430fb3b5aafb0984b2c4",
        "x86_64-macos" => "87d27fa8adc68dee59bfbf2e22a6d34ef717c34d6bf1d8af2a56fc929d9ce0eb",
        _ => return None,
    })
}

pub fn hex_sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Where all checkouts on this machine share things.
pub fn cache() -> Result<PathBuf> {
    let home = std::env::var("HOME").map_err(|_| "HOME isn't set")?;
    Ok(Path::new(&home).join(".cache/kepler"))
}

/// Returns the folder of the wasi-sdk. Downloads it the first time.
pub fn wasi_sdk() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("WASI_SDK_PATH") {
        return Ok(path.into());
    }
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        arch => arch,
    };
    let host = format!("{arch}-{}", std::env::consts::OS);
    let want = sha256(&host)
        .ok_or_else(|| format!("no wasi-sdk is pinned for {host}: set WASI_SDK_PATH"))?;
    let major = VERSION.split('.').next().unwrap_or(VERSION);
    let releases = "https://github.com/WebAssembly/wasi-sdk/releases/download";
    let name = format!("wasi-sdk-{VERSION}-{host}");
    unpacked(&name, &format!("{releases}/wasi-sdk-{major}"), want)
}

/// Returns the folder with the content of `<name>.tar.gz`, which holds one folder of that name.
/// Downloads it from below `url` the first time, and refuses it if its hash is another one.
///
/// It lives outside `target`, so that all worktrees and CI caches share one.
pub fn unpacked(name: &str, url: &str, want: &str) -> Result<PathBuf> {
    let cache = cache()?;
    let folder = cache.join(name);
    // Tests ask for the same one at the same time.
    static ONE_BY_ONE: Mutex<()> = Mutex::new(());
    let _turn = ONE_BY_ONE.lock().unwrap_or_else(PoisonError::into_inner);
    // It gets this name only when it's complete.
    if folder.exists() {
        return Ok(folder);
    }
    let fail = |e: std::io::Error| format!("can't install {name}: {e}");
    // Another build can do this at the same time, so each has its own folder until the end.
    let work = cache.join(format!("work-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&work).map_err(fail)?;
    let archive = work.join("archive.tar.gz");
    let (archive_arg, work_arg) = (archive.display().to_string(), work.display().to_string());
    let url = format!("{url}/{name}.tar.gz");
    let install = || {
        eprintln!("downloading {url}");
        let curl = ["-fsSL", "--retry", "3", "-o", &archive_arg, &url];
        run::output("curl", &curl)?;
        let got = hex_sha256(&std::fs::read(&archive).map_err(fail)?);
        if got != want {
            return Err(format!("{url} has the SHA-256 {got}, expected {want}"));
        }
        run::output("tar", &["-xzf", &archive_arg, "-C", &work_arg])?;
        match std::fs::rename(work.join(name), &folder) {
            Err(e) if !folder.exists() => Err(fail(e)),
            _ => Ok(()),
        }
    };
    let result = install();
    let _ = std::fs::remove_dir_all(&work);
    result.map(|()| folder)
}
