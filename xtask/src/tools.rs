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
    let url = format!("{url}/{name}.tar.gz");
    installed(name, |work, folder| {
        let archive = download(&url, want, work)?;
        let (archive, work_arg) = (archive.display().to_string(), work.display().to_string());
        run::output("tar", &["-xzf", &archive, "-C", &work_arg])?;
        rename(&work.join(name), folder)
    })
}

/// Valgrind, whose callgrind counts the instructions of the benchmarks. Ubuntu 24.04 has 3.22,
/// which stops at some AVX instructions in Jolt.
const VALGRIND: &str = "3.28.1";
/// The same as in `sha512.sum` on the download page.
const VALGRIND_SHA256: &str = "7e3b7a78a2a98bb66152568307c6ada34fa792f5a284d4b684b8dabae508edcb";

/// Returns the program `valgrind`. Builds it from source the first time, which takes about three
/// minutes, so CI keeps it in its cache.
pub fn valgrind() -> Result<PathBuf> {
    let name = format!("valgrind-{VALGRIND}");
    let url = format!("https://sourceware.org/pub/valgrind/{name}.tar.bz2");
    let folder = installed(&name, |work, folder| {
        let archive = download(&url, VALGRIND_SHA256, work)?;
        let (archive, work_arg) = (archive.display().to_string(), work.display().to_string());
        run::output("tar", &["-xjf", &archive, "-C", &work_arg])?;
        let source = work.join(&name);
        let prefix = format!("--prefix={}", folder.display());
        let configure = ["./configure", "--quiet", "--enable-only64bit", &prefix];
        let jobs = std::thread::available_parallelism().map_or(2, usize::from);
        // It finds its tools by the prefix, so it is built for the final folder and installed below
        // `work` until it is complete.
        let root = work.join("root");
        let destdir = format!("DESTDIR={}", root.display());
        eprintln!("building {name}");
        for (program, args) in [
            ("sh", &configure[..]),
            ("make", &[&format!("-j{jobs}"), "--silent"][..]),
            ("make", &["--silent", "install-strip", &destdir][..]),
        ] {
            let mut step = run::command(program, args);
            step.current_dir(&source);
            let out = step.output().map_err(|e| format!("{program}: {e}"))?;
            if !out.status.success() {
                let why = String::from_utf8_lossy(&out.stderr);
                return Err(format!(
                    "can't build {name}: {program} {}\n{why}",
                    args.join(" ")
                ));
            }
        }
        let built = folder.strip_prefix("/").map_err(|_| "a relative cache")?;
        rename(&root.join(built), folder)
    })?;
    Ok(folder.join("bin").join("valgrind"))
}

/// Returns `cache/<name>`. If it isn't there, `install` makes it from a folder of its own, which
/// it may use for anything.
fn installed(name: &str, install: impl FnOnce(&Path, &Path) -> Result) -> Result<PathBuf> {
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
    let result = install(&work, &folder);
    let _ = std::fs::remove_dir_all(&work);
    result.map(|()| folder)
}

/// Downloads a file into `work`, and refuses it if its hash is another one.
fn download(url: &str, want: &str, work: &Path) -> Result<PathBuf> {
    let archive = work.join("archive");
    let archive_arg = archive.display().to_string();
    eprintln!("downloading {url}");
    run::output("curl", &["-fsSL", "--retry", "3", "-o", &archive_arg, url])?;
    let bytes = std::fs::read(&archive).map_err(|e| format!("{url}: {e}"))?;
    let got = hex_sha256(&bytes);
    if got != want {
        return Err(format!("{url} has the SHA-256 {got}, expected {want}"));
    }
    Ok(archive)
}

/// Gives a complete folder its final name. Another build may have done the same already.
fn rename(from: &Path, to: &Path) -> Result {
    match std::fs::rename(from, to) {
        Err(e) if !to.exists() => Err(format!("can't install {}: {e}", to.display())),
        _ => Ok(()),
    }
}
