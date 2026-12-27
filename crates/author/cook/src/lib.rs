//! Builds a script crate as wasm, checks it and stores it by content hash.
//!
//! A script crate is a library that depends on `kepler-sdk` only. [`Cook::cook`] refuses it before
//! it builds anything if:
//!
//! - it doesn't depend on this workspace's `kepler-sdk`, depends on another crate, on any
//!   platform, or has a build script;
//! - its source has a `static`, which a snapshot misses, or the word `clippy`: a `cfg` on it could
//!   show Clippy other code than the one that runs;
//! - Clippy finds a function, type or macro that `crates/sim/clippy.toml` bans, such as `f64::sin`.
//!   Clippy looks at the release builds for wasm and for this machine, as release is what runs, and
//!   a shipped game compiles its scripts as native code.
//!
//! Every file that rustc read for either build is scanned for a `static` and `clippy`, also one that `#[path]`
//! or `include!` brought in. Then it builds the crate for `wasm32-unknown-unknown` with a small
//! stack, loads the result as the engine does, and puts it in a [`Store`] under the SHA-256 of its
//! bytes. The same source and toolchain give the same bytes, also in another checkout: cargo passes
//! paths relative to the workspace.
//!
//! Cooks that share a build folder take turns: they hold a lock on `kepler-cook/lock` in it, so
//! that one doesn't read the files of another's build.

mod check;
mod store;

use std::{
    ffi::OsStr,
    fmt, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

pub use store::{Hash, Store};

/// The stack of a wasm build, in bytes. The engine resets a script's memory after each call, and
/// Rust's default stack of 1 MiB makes that slow.
pub const STACK: u32 = 32 * 1024;

const WASM: &str = "wasm32-unknown-unknown";

/// The SDK that a script crate must use: this workspace's.
const SDK: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../sdk/Cargo.toml");

/// The rules of `crates/sim`. They are the rules for scripts too.
const RULES: &str = include_str!("../../../sim/clippy.toml");

/// The lints that use [`RULES`]. `forbid`, so that a script can't `allow` them.
const LINTS: [&str; 3] = [
    "clippy::disallowed_methods",
    "clippy::disallowed_types",
    "clippy::disallowed_macros",
];

/// Why a crate wasn't cooked.
#[derive(Debug)]
pub enum Error {
    /// A command didn't start, or a file couldn't be read or written.
    Io(String),
    /// It isn't a script crate. The text says why.
    NotAScript(String),
    /// A `static` in its source.
    Static { file: PathBuf, line: usize },
    /// The word `clippy` in its source. A `cfg` on it would hide code from the lints.
    Clippy { file: PathBuf, line: usize },
    /// Clippy refused it. The text is Clippy's.
    Lints(String),
    /// It doesn't build. The text is the compiler's.
    Build(String),
    /// It built, but the engine doesn't load it.
    Load(kepler_script::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(text) => write!(f, "{text}"),
            Self::NotAScript(why) => write!(f, "not a script crate: {why}"),
            Self::Static { file, line } => write!(
                f,
                "{}:{line}: a snapshot misses state in a `static`. Keep it in the world, or use a `const`",
                file.display()
            ),
            Self::Clippy { file, line } => write!(
                f,
                "{}:{line}: a script doesn't name `clippy`, as `cfg(clippy)` would hide code from the lints. Set lint levels in the `[lints]` of Cargo.toml",
                file.display()
            ),
            Self::Lints(text) => write!(f, "the script breaks a rule of determinism:\n{text}"),
            Self::Build(text) => write!(f, "the script doesn't build:\n{text}"),
            Self::Load(error) => write!(f, "the engine doesn't load the script: {error}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

/// A script that passed every check and is in the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cooked {
    pub hash: Hash,
    /// The file in the store.
    pub path: PathBuf,
    /// What it offers, sorted: the names that the game's data uses.
    pub names: Vec<String>,
}

/// Cooks script crates into one store.
pub struct Cook {
    cargo: PathBuf,
    target_dir: PathBuf,
    store: Store,
}

impl Cook {
    /// Builds in `target_dir` and stores in `store`. It uses the `cargo` that runs it, if any.
    pub fn new(target_dir: impl Into<PathBuf>, store: Store) -> Self {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        Self {
            cargo: cargo.into(),
            target_dir: target_dir.into(),
            store,
        }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Checks, builds and stores the crate of `manifest`, its `Cargo.toml`. The crate's lockfile
    /// must be up to date.
    ///
    /// # Errors
    /// The first check that it fails, cheapest first. See [`Error`].
    pub fn cook(&self, manifest: &Path) -> Result<Cooked, Error> {
        let _turn = self.lock()?;
        let package = self.package(manifest)?;
        check::statics(&package.source)?;
        self.lints(manifest, Some(WASM))?;
        let native = self.lints(manifest, None)?;
        check::compiled(&native, &package)?;
        let bytes = self.build(manifest, &package.library)?;
        let dep_info = self.release().join(format!("{}.d", package.library));
        check::compiled(&dep_info, &package)?;
        let script = kepler_script::Script::wasm(&kepler_script::Engine::new(), &bytes)
            .map_err(Error::Load)?;
        let (hash, path) = self.store.put(&bytes)?;
        Ok(Cooked {
            hash,
            path,
            names: script.names().map(str::to_owned).collect(),
        })
    }

    fn package(&self, manifest: &Path) -> Result<check::Package, Error> {
        let mut cargo = self.cargo();
        // No `--filter-platform`: a dependency for any platform is refused, as a native build
        // would compile it.
        cargo.args(["metadata", "--format-version", "1", "--locked"]);
        cargo.arg("--manifest-path").arg(manifest);
        let metadata = run(cargo).map_err(Error::NotAScript)?;
        let manifest = fs::canonicalize(manifest)?;
        let sdk = fs::canonicalize(SDK)?;
        check::package(&metadata, &manifest, &sdk).map_err(Error::NotAScript)
    }

    /// Holds the build folder until it is dropped.
    fn lock(&self) -> Result<fs::File, Error> {
        let folder = self.target_dir.join("kepler-cook");
        fs::create_dir_all(&folder)?;
        let file = fs::File::create(folder.join("lock"))?;
        file.lock()?;
        Ok(file)
    }

    /// `target` is `None` for this machine. Gives cargo's `.d` file of the library, which lists the
    /// files that rustc read.
    fn lints(&self, manifest: &Path, target: Option<&str>) -> Result<PathBuf, Error> {
        // Absolute: cargo runs Clippy in another folder. `lock` made it.
        let folder = fs::canonicalize(self.target_dir.join("kepler-cook"))?;
        fs::write(folder.join("clippy.toml"), RULES)?;
        let mut cargo = self.cargo();
        cargo
            // Release, as the build: `cfg(debug_assertions)` must not hide code from the lints.
            .args(["clippy", "--locked", "--quiet", "--release", "--lib"])
            .arg("--message-format=json-render-diagnostics")
            .arg("--manifest-path")
            .arg(manifest)
            .arg("--target-dir")
            .arg(&self.target_dir)
            .env("CLIPPY_CONF_DIR", &folder);
        if let Some(target) = target {
            cargo.args(["--target", target]);
        }
        cargo.arg("--");
        for lint in LINTS {
            cargo.args(["--forbid", lint]);
        }
        let messages = run(cargo).map_err(Error::Lints)?;
        let manifest = fs::canonicalize(manifest)?;
        check::dep_info(&messages, &manifest)
            .ok_or_else(|| Error::Io(format!("clippy gave no library for {}", manifest.display())))
    }

    fn build(&self, manifest: &Path, library: &str) -> Result<Vec<u8>, Error> {
        let mut cargo = self.cargo();
        cargo
            .args(["rustc", "--locked", "--quiet", "--release", "--lib"])
            .args(["--target", WASM, "--crate-type", "cdylib"])
            .arg("--manifest-path")
            .arg(manifest)
            .arg("--target-dir")
            .arg(&self.target_dir)
            .arg("--")
            // Clippy sets `cfg(clippy)`, and the build too. A script can't name it, but this
            // keeps the `cfg` set of the build the one Clippy saw: both are release builds for
            // wasm with the same flags.
            .args(["--cfg", "clippy"])
            .arg(format!("-Clink-arg=-zstack-size={STACK}"));
        run(cargo).map_err(Error::Build)?;
        Ok(fs::read(self.release().join(format!("{library}.wasm")))?)
    }

    fn release(&self) -> PathBuf {
        self.target_dir.join(WASM).join("release")
    }

    fn cargo(&self) -> Command {
        let mut cargo = Command::new(&self.cargo);
        // Flags from the environment would change the bytes, and so the hash.
        for name in [
            "RUSTFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
            "CARGO_BUILD_RUSTFLAGS",
        ] {
            cargo.env_remove(name);
        }
        cargo
    }
}

/// Its standard output, or what it wrote on standard error.
fn run(mut command: Command) -> Result<String, String> {
    let program = command.get_program().to_owned();
    let name = Path::new(&program)
        .file_name()
        .unwrap_or(OsStr::new("cargo"));
    let output = command
        .output()
        .map_err(|e| format!("{} doesn't start: {e}", name.display()))?;
    if output.status.success() {
        String::from_utf8(output.stdout).map_err(|e| e.to_string())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}
