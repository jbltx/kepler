//! Builds a script crate as wasm, checks it and stores it by content hash. [`cook_model`] does the
//! same for a model.
//!
//! A script crate is a library that depends on `kepler-sdk` only. [`Cook::cook`] refuses it before
//! it builds anything if:
//!
//! - it doesn't depend on this workspace's `kepler-sdk`, depends on another crate, on any
//!   platform, or has features or a build script: a game could turn on a feature cook didn't see;
//! - it doesn't start with `#![no_std]`: with it, the compiler refuses all of Rust's `std`, which
//!   can ask the machine for the time or a random number, in every build of the script;
//! - its source has a `static`, which a snapshot misses, or the word `clippy`: a `cfg` on it could
//!   show Clippy other code than the one that runs;
//! - its source has a word that lets the machine in, such as `env!` or `extern`, or it
//!   reads a file outside its folder;
//! - its source has a word that reads an address, such as `addr`;
//! - Clippy finds a function, type or macro that `crates/sim/clippy.toml` bans, such as `f64::sin`.
//!   Clippy looks at the release builds for wasm and for this machine, as release is what runs, and
//!   a shipped game compiles its scripts as native code. In native code it also refuses `unsafe`,
//!   which can read the machine's clock or any memory, and an address used as a number, such as
//!   `&raw const x as usize` or `{:p}`: it differs in each run.
//!
//! Every Rust file that rustc read for either build is scanned for a `static` and `clippy`, also one
//! that `#[path]` or `include!` brought in. Text and bytes that the script embeds are data and may
//! hold anything, but if cook can't tell them from code, it refuses them. Then it builds the crate
//! for `wasm32-unknown-unknown` with a small stack, loads the result as the engine does, and puts it
//! in a [`Store`] under the SHA-256 of its bytes.
//!
//! The same source, lockfile and toolchain give the same bytes, wherever the script, the engine and
//! cargo's home are. For that, cook builds in a workspace of its own: see `stage`. It takes
//! `opt-level` and `overflow-checks` from the script's release profile, and nothing else.
//!
//! Cargo runs with a known environment, the engine's toolchain and no config file but the one in
//! cargo's home, so that every pass sees the same code: see `Cook::cargo`.
//!
//! Cooks that share a build folder take turns: they hold a lock on `kepler-cook/lock` in it, so
//! that one doesn't read the files of another's build.

mod check;
mod model;
mod stage;
mod store;

use std::{
    ffi::OsStr,
    fmt, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

pub use model::{CookedModel, ModelError, cook_model};
pub use store::{Hash, Store};

/// The stack of a wasm build, in bytes. The engine resets a script's memory after each call, and
/// Rust's default stack of 1 MiB makes that slow.
pub const STACK: u32 = 32 * 1024;

const WASM: &str = "wasm32-unknown-unknown";

/// Cargo's name for the target of this machine. Without a `--target`, a cargo config could choose
/// wasm, and nothing would look at the native code.
const NATIVE: &str = "host-tuple";

/// The engine's toolchain.
const TOOLCHAIN: &str = include_str!("../../../../rust-toolchain.toml");

/// What cargo gets from the environment: what it needs to find its tools and files and to download.
/// Nothing here chooses code or flags.
const ENVIRONMENT: [&str; 24] = [
    "PATH",
    "HOME",
    "RUSTUP_HOME",
    "TMPDIR",
    // Windows, also to find its linker.
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
    // The network and the load of the machine.
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "NO_PROXY",
    "SSL_CERT_FILE",
    "CARGO_NET_OFFLINE",
    "CARGO_BUILD_JOBS",
];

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

/// What to use instead, after the compiler's errors.
const INSTEAD: &str = "\
A script has no `std`, so that it does the same on every machine:
- for `String`, `Vec`, `Box`, `vec!` and `format!`: `use kepler_sdk::prelude::*;`
- for `x.sqrt()`, `x.sin()`, `x.max(y)`: `kepler_sdk::math::sqrt(x)` and the like
- for `HashMap` and `HashSet`: `kepler_sdk::alloc::collections::BTreeMap` and `BTreeSet`
- for another `std::...`: `core::...` or `kepler_sdk::alloc::...`, if it's there";

/// Lints for code that uses an address as a number, in the native pass. In native code, an address
/// differs in each run, so two players could get two results. In wasm it is the same everywhere.
///
/// `implicit_provenance_casts` finds each cast of a pointer to a number, such as
/// `&raw const x as usize`. It is unstable, so only the script crate's Clippy pass gets
/// `RUSTC_BOOTSTRAP` for it. That pass builds nothing, and the wasm build stays on stable Rust.
/// `pointer_format` finds `{:p}`, and `{:?}` of a pointer. The other two find a function cast to a
/// number, or compared by address.
const ADDRESSES: [&str; 5] = [
    "implicit_provenance_casts",
    "clippy::pointer_format",
    "clippy::fn_to_numeric_cast_any",
    "function_casts_as_integer",
    "unpredictable_function_pointer_comparisons",
];

/// Why cook refuses an address as a number.
const ADDRESS: &str = "an address differs in each run of a native build, so a script doesn't use one as a number, print one or compare two by their order. Compare with `core::ptr::eq`, or give things an index";

/// Why a crate wasn't cooked.
#[derive(Debug)]
pub enum Error {
    /// A command didn't start, or a file couldn't be read or written.
    Io(String),
    /// It isn't a script crate. The text says why.
    NotAScript(String),
    /// Its root file doesn't start with `#![no_std]`.
    Std { file: PathBuf },
    /// A `static` in its source.
    Static { file: PathBuf, line: usize },
    /// The word `clippy` in its source. A `cfg` on it would hide code from the lints.
    Clippy { file: PathBuf, line: usize },
    /// A word in its source that lets the machine or its environment in, such as `env`.
    Machine { file: PathBuf, line: usize },
    /// A word in its source that reads an address, such as `addr`.
    Address { file: PathBuf, line: usize },
    /// A file that it reads from outside its folder.
    Outside { file: PathBuf },
    /// A file that isn't named `.rs`, and could be code or data.
    Unclear { file: PathBuf },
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
            Self::Std { file } => write!(
                f,
                "{}: a script starts with `#![no_std]`, without a `cfg_attr`. Tests that need `std` go in the folder `tests` next to `src`.\n{INSTEAD}",
                file.display()
            ),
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
            Self::Machine { file, line } => write!(
                f,
                "{}:{line}: a script is the same on every machine, so it doesn't use the words `env`, `option_env`, `extern`, `asm`, `global_asm` and `naked_asm`, also not as the name of a variable. For `extern crate alloc`, use `kepler_sdk::alloc`",
                file.display()
            ),
            Self::Address { file, line } => write!(
                f,
                "{}:{line}: {ADDRESS}. So a script doesn't use the words `addr`, `expose_provenance`, `map_addr`, `align_offset`, `is_aligned` and `is_aligned_to`, also not as the name of a variable",
                file.display()
            ),
            Self::Outside { file } => write!(
                f,
                "{}: the script reads this file from outside its folder, and another machine could have another one there. Move it into the folder of its Cargo.toml",
                file.display()
            ),
            Self::Unclear { file } => write!(
                f,
                "{}: this file could be code or data. If it is code, name it `.rs`. If it is data for `include_str!` or `include_bytes!`, don't use the words `include` and `path` in the script's code, also not as the name of a variable",
                file.display()
            ),
            Self::Lints(text) => write!(
                f,
                "the script breaks a rule of determinism:\n{text}\n{INSTEAD}"
            ),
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
        // Cargo runs in another folder.
        let manifest = &std::path::absolute(manifest)?;
        let _turn = self.lock()?;
        let package = self.package(manifest)?;
        check::no_std(&package.file)?;
        check::statics(&package.source)?;
        let wasm = self.lints(manifest, WASM)?;
        check::compiled(&wasm.dep_info, &package, &[])?;
        let native = self.lints(manifest, NATIVE)?;
        check::compiled(&native.dep_info, &package, &[])?;
        let bytes = self.build(&package, &wasm)?;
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
        let mut cargo = self.cargo()?;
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

    /// Gives rustc's `.d` file of the library, which lists the files that it read, and the profile.
    fn lints(&self, manifest: &Path, target: &str) -> Result<check::Checked, Error> {
        // Absolute, as cargo runs in another folder. `lock` made it.
        let folder = fs::canonicalize(self.target_dir.join("kepler-cook"))?;
        fs::write(folder.join("clippy.toml"), RULES)?;
        let mut cargo = self.cargo()?;
        cargo
            // Release, as the build: `cfg(debug_assertions)` must not hide code from the lints.
            .args(["clippy", "--locked", "--quiet", "--release", "--lib"])
            .arg("--message-format=json-render-diagnostics")
            .arg("--manifest-path")
            .arg(manifest)
            .args(["--target", target])
            .env("CLIPPY_CONF_DIR", &folder)
            .arg("--");
        for lint in LINTS {
            cargo.args(["--forbid", lint]);
        }
        // For wasm, `script!` itself has some, and the sandbox holds it.
        if target == NATIVE {
            cargo.args(["--forbid", "unsafe_code"]);
            for lint in ADDRESSES {
                cargo.args(["--forbid", lint]);
            }
            // Each crate of the script's workspace gets the flag, so each needs it. This pass only
            // checks: the build of the wasm runs without it, on stable Rust. A shipped game builds
            // its scripts on stable too, so the pass allows no other unstable feature.
            cargo
                .arg("-Zcrate-attr=feature(strict_provenance_lints)")
                .arg("-Zallow-features=strict_provenance_lints")
                .env("RUSTC_BOOTSTRAP", "1");
        }
        let messages = run(cargo).map_err(|text| {
            if ADDRESSES
                .iter()
                .any(|lint| text.contains(&lint.replace('_', "-")))
            {
                Error::Lints(format!("{text}\n{ADDRESS}"))
            } else {
                Error::Lints(text)
            }
        })?;
        let manifest = fs::canonicalize(manifest)?;
        check::checked(&messages, &manifest)
    }

    /// Builds what Clippy checked, in a workspace that is the same on every machine.
    fn build(&self, package: &check::Package, checked: &check::Checked) -> Result<Vec<u8>, Error> {
        let folder = fs::canonicalize(self.target_dir.join("kepler-cook"))?.join("stage");
        // Nothing may stay from another script.
        if folder.exists() {
            fs::remove_dir_all(&folder)?;
        }
        let sdk = fs::canonicalize(SDK)?;
        let engine = sdk.ancestors().nth(2).unwrap_or(&sdk);
        stage::write(&folder, engine, package, checked)?;
        let mut cargo = self.cargo()?;
        cargo
            // Offline: the passes before had everything, at the versions in the lockfile.
            .args(["rustc", "--offline", "--quiet", "--release", "--lib"])
            .args(["--target", WASM, "--crate-type", "cdylib"])
            .arg("--manifest-path")
            .arg(folder.join("script/Cargo.toml"))
            .env("CARGO_ENCODED_RUSTFLAGS", stage::flags(package))
            .arg("--")
            // Clippy sets `cfg(clippy)`, and the build too. A script can't name it, but this
            // keeps the `cfg` set of the build the one Clippy saw: both are release builds for
            // wasm with the same flags.
            .args(["--cfg", "clippy"])
            .arg(format!("-Clink-arg=-zstack-size={STACK}"));
        run(cargo).map_err(Error::Build)?;
        let output = self.release().join(&package.library);
        let dependencies: Vec<_> = package.registry.iter().map(PathBuf::as_path).collect();
        let copy = folder.join(stage::ENGINE);
        check::compiled(
            &output.with_extension("d"),
            package,
            &[&dependencies[..], &[&copy]].concat(),
        )?;
        Ok(fs::read(output.with_extension("wasm"))?)
    }

    fn release(&self) -> PathBuf {
        self.target_dir.join(WASM).join("release")
    }

    /// Cargo with a known environment. This is the one place that decides what a pass can depend on
    /// besides the crate: a flag, target, wrapper or profile from elsewhere could make cook check
    /// other code than it builds, or change the bytes and so the hash.
    fn cargo(&self) -> Result<Command, Error> {
        let target_dir = std::path::absolute(&self.target_dir)?;
        let mut cargo = Command::new(&self.cargo);
        cargo.env_clear();
        for name in ENVIRONMENT {
            if let Some(value) = std::env::var_os(name) {
                cargo.env(name, value);
            }
        }
        if let Some(home) = std::env::var_os("CARGO_HOME") {
            cargo.env("CARGO_HOME", std::path::absolute(home)?);
        }
        // Cargo reads the config files of the folder it runs in and those above it. The root has
        // none, so only the one in cargo's home is left, for its registries and proxies.
        if let Some(root) = Path::new(SDK).ancestors().last() {
            cargo.current_dir(root);
        }
        // Rustup reads `rust-toolchain.toml` from that folder too, so it needs the name.
        if let Some(channel) = channel(TOOLCHAIN) {
            cargo.env("RUSTUP_TOOLCHAIN", channel);
        }
        // These win over the config in cargo's home. An empty one means none.
        cargo
            .env("CARGO_ENCODED_RUSTFLAGS", "")
            .env("RUSTC_WRAPPER", "")
            .env("RUSTC_WORKSPACE_WRAPPER", "")
            .env("CARGO_INCREMENTAL", "0")
            .env("CARGO_TARGET_DIR", &target_dir)
            .env("CARGO_BUILD_BUILD_DIR", &target_dir);
        Ok(cargo)
    }
}

/// The channel in the text of a `rust-toolchain.toml`.
fn channel(toolchain: &str) -> Option<&str> {
    toolchain
        .lines()
        .find_map(|line| line.strip_prefix("channel = \"")?.strip_suffix('"'))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_engine_s_toolchain() {
        let channel = channel(TOOLCHAIN).unwrap();
        assert!(
            channel.starts_with(|c: char| c.is_ascii_digit()),
            "{channel}"
        );
    }
}
