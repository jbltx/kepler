//! What our dependencies may be: their licenses, where they come from, and known security problems.
//!
//! The first two depend only on our files, so every gate checks them. The list of known problems
//! changes without us. A gate looks only at the packages that the change adds, so that an entry from
//! today doesn't stop everybody. The nightly run looks at all of them.

use std::{collections::BTreeSet, process::Command};

use serde_json::Value;

use crate::{
    Result, mutants,
    run::{command, output, read, show_command},
    tools,
};

const CONFIG: &str = "gates/rules/deny.toml";
const VERSION: &str = "0.22.3";

/// The program for this machine, with its hash from the release page. A new version needs new ones.
fn release() -> Option<(&'static str, &'static str)> {
    Some(match (std::env::consts::ARCH, std::env::consts::OS) {
        ("aarch64", "linux") => (
            "aarch64-unknown-linux-musl",
            "7058ed596d0c395c793f8b9da2a5f9c1701bcf80988bead0e3774b30fc15b68d",
        ),
        ("aarch64", "macos") => (
            "aarch64-apple-darwin",
            "be9bf38764d7b87998a27cd1897e507161bd6ac18fca12609cb292b6853ba4c9",
        ),
        ("x86_64", "linux") => (
            "x86_64-unknown-linux-musl",
            "f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c",
        ),
        _ => return None,
    })
}

/// Downloads it the first time.
fn program() -> Result<String> {
    let (host, sha256) = release().ok_or("no cargo-deny is pinned for this machine")?;
    let url = format!("https://github.com/EmbarkStudios/cargo-deny/releases/download/{VERSION}");
    let folder = tools::unpacked(&format!("cargo-deny-{VERSION}-{host}"), &url, sha256)?;
    Ok(folder.join("cargo-deny").display().to_string())
}

fn cargo_deny(config: &str, args: &[&str]) -> Result<Command> {
    let mut command = command(&program()?, &["--locked", "--config", config]);
    command.args(args);
    Ok(command)
}

/// For the gate.
pub fn check() -> Result {
    let args = ["check", "--hide-inclusion-graph", "licenses", "sources"];
    show_command(&mut cargo_deny(CONFIG, &args)?).map_err(|e| {
        format!("{e}\nA dependency needs a license from {CONFIG}, and has to come from crates.io.")
    })?;

    let before = output(
        "git",
        &["show", &format!("{}:Cargo.lock", mutants::base()?)],
    )?;
    let before = packages(&before);
    let now = packages(&read("Cargo.lock")?);
    let new: BTreeSet<Package> = now.difference(&before).cloned().collect();
    if new.is_empty() {
        println!("no new dependency, so nothing to look up");
        return Ok(());
    }
    judge(known_problems(cargo_deny(CONFIG, &LOOK_UP)?)?, &new)?;
    println!("no known problem in {} new packages", new.len());
    Ok(())
}

/// Refuses the problems of new packages.
fn judge(problems: Vec<(Package, String)>, new: &BTreeSet<Package>) -> Result {
    let ours = problems.into_iter().filter(|(p, _)| new.contains(p));
    let ours: Vec<String> = ours.map(|(_, text)| text).collect();
    if ours.is_empty() {
        return Ok(());
    }
    let list = ours.join("\n");
    Err(format!("{list}\nTake another version or another crate."))
}

/// For the nightly run: known problems in all dependencies.
pub fn advisories() -> Result {
    show_command(&mut cargo_deny(CONFIG, &["check", "advisories"])?)
}

/// Name and version.
type Package = (String, String);

/// Those from outside in a `Cargo.lock`. Our own have no source.
fn packages(lock: &str) -> BTreeSet<Package> {
    let field = |package: &str, name: &str| {
        let start = format!("{name} = \"");
        let mut lines = package.lines();
        lines.find_map(|line| Some(line.strip_prefix(&start)?.strip_suffix('"')?.to_owned()))
    };
    let all = lock.split("[[package]]");
    all.filter_map(|package| {
        field(package, "source")?;
        Some((field(package, "name")?, field(package, "version")?))
    })
    .collect()
}

const LOOK_UP: [&str; 4] = ["--format", "json", "check", "advisories"];

/// Every problem that cargo-deny finds, with the package that has it.
fn known_problems(mut look_up: Command) -> Result<Vec<(Package, String)>> {
    let out = look_up
        .output()
        .map_err(|e| format!("can't run cargo-deny: {e}"))?;
    // It exits with an error for a problem too, so only the summary says that it got to the end.
    let said = String::from_utf8_lossy(&out.stderr);
    let lines: Vec<Value> = said
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    if !lines.iter().any(|line| line["type"] == "summary") {
        return Err(format!("can't look up known problems:\n{said}"));
    }
    let errors = lines
        .iter()
        .map(|line| &line["fields"])
        .filter(|fields| fields["severity"] == "error");
    Ok(errors
        .flat_map(|fields| {
            let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
            let id = text(&fields["advisory"]["id"]);
            let message = text(&fields["message"]);
            let graphs = fields["graphs"].as_array().cloned().unwrap_or_default();
            graphs.into_iter().map(move |graph| {
                let package = (
                    text(&graph["Krate"]["name"]),
                    text(&graph["Krate"]["version"]),
                );
                let line = format!("{} {}: {message} {id}", package.0, package.1);
                (package, line.trim_end().to_owned())
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    use super::*;

    /// The checkout. A test starts in the folder of its crate.
    fn root() -> PathBuf {
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("..")
    }

    fn folder(name: &str) -> PathBuf {
        let folder = crate::run::target().unwrap().join("tmp").join(name);
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn run(folder: &Path, program: &str, args: &[&str]) {
        crate::run::bytes_in(folder, program, args).unwrap();
    }

    fn commit(folder: &Path) {
        run(folder, "git", &["init", "--quiet", "-b", "main"]);
        run(folder, "git", &["add", "."]);
        let who = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
        let args = [&who[..], &["commit", "--quiet", "--message", "a"]].concat();
        run(folder, "git", &args);
    }

    /// Writes a crate `a` and one that it needs, and runs the check on them.
    fn dependency(name: &str, license: &str, from_git: bool) -> String {
        let folder = folder(name);
        let package = |name: &str, license: &str, rest: &str| {
            let at = folder.join(name);
            fs::create_dir_all(at.join("src")).unwrap();
            fs::write(at.join("src/lib.rs"), "").unwrap();
            let text = format!(
                "[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nedition = \"2024\"\n\
                 license = \"{license}\"\n{rest}"
            );
            fs::write(at.join("Cargo.toml"), text).unwrap();
            at
        };
        let b = package("b", license, "");
        let place = if from_git {
            commit(&b);
            format!("git = \"file://{}\"", b.display())
        } else {
            "path = \"../b\"".into()
        };
        let rest = format!("[workspace]\n[dependencies]\nb = {{ {place} }}\n");
        let a = package("a", "MIT", &rest);
        run(&a, "cargo", &["generate-lockfile"]);
        let config = root().join(CONFIG).display().to_string();
        let args = ["check", "--hide-inclusion-graph", "licenses", "sources"];
        let mut check = cargo_deny(&config, &args).unwrap();
        // CI asks for colors, which would sit between the words.
        check.current_dir(&a).env("CARGO_TERM_COLOR", "never");
        let out = check.output().unwrap();
        // The verdict is on one, and the reasons are on the other.
        let said = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
        assert_eq!(out.status.success(), !said.contains("FAILED"), "{said}");
        said
    }

    #[test]
    fn refuses_a_license_that_is_not_on_the_list() {
        let said = dependency("deny-gpl", "GPL-3.0-only", false);
        assert!(said.contains("licenses FAILED, sources ok"), "{said}");
        // The font licenses are only for one crate.
        let said = dependency("deny-font", "OFL-1.1", false);
        assert!(said.contains("licenses FAILED, sources ok"), "{said}");
        let said = dependency("deny-mit", "GPL-3.0-only OR MIT", false);
        assert!(said.contains("licenses ok, sources ok"), "{said}");
    }

    #[test]
    fn refuses_a_dependency_from_elsewhere() {
        let said = dependency("deny-git", "MIT", true);
        assert!(said.contains("licenses ok, sources FAILED"), "{said}");
    }

    /// Looks up our own dependencies in the list in `<folder>/list` instead of the real one.
    fn look_up_in(folder: &Path) -> Result<Vec<(Package, String)>> {
        let config = fs::read_to_string(root().join(CONFIG)).unwrap();
        let place = format!("[advisories]\ndb-path = \"{}\"", folder.display());
        let ours = folder.join("deny.toml");
        fs::write(&ours, config.replace("[advisories]", &place)).unwrap();
        let mut look_up = cargo_deny(&ours.display().to_string(), &LOOK_UP).unwrap();
        let instead = format!("url.file://{}/list.insteadOf", folder.display());
        look_up
            .current_dir(root())
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", instead)
            .env(
                "GIT_CONFIG_VALUE_0",
                "https://github.com/RustSec/advisory-db",
            );
        known_problems(look_up)
    }

    #[test]
    fn finds_a_known_problem() {
        let folder = folder("deny-advisory");
        let list = folder.join("list");
        fs::create_dir_all(list.join("crates/libm")).unwrap();
        let entry = "```toml\n[advisory]\nid = \"RUSTSEC-2020-0001\"\npackage = \"libm\"\n\
                     date = \"2020-01-01\"\n[versions]\npatched = []\n```\n\n# It is bad\n\nVery.\n";
        fs::write(list.join("crates/libm/RUSTSEC-2020-0001.md"), entry).unwrap();
        commit(&list);
        let problems = look_up_in(&folder).unwrap();
        let [(package, text)] = &problems[..] else {
            panic!("{problems:?}");
        };
        assert_eq!(package.0, "libm");
        assert!(text.ends_with(": It is bad RUSTSEC-2020-0001"), "{text}");

        let lock = fs::read_to_string(root().join("Cargo.lock")).unwrap();
        let mut all = packages(&lock);
        assert!(judge(problems.clone(), &all).unwrap_err().contains(text));
        // One that `main` has too is for the nightly run.
        assert!(all.remove(package));
        assert_eq!(judge(problems, &all), Ok(()));
    }

    #[test]
    fn a_list_that_is_not_there_is_an_error() {
        let why = look_up_in(&folder("deny-no-advisories")).unwrap_err();
        assert!(why.starts_with("can't look up known problems"), "{why}");
    }

    #[test]
    fn a_lock_file_names_the_packages_from_outside() {
        let lock = "version = 4\n\n[[package]]\nname = \"ours\"\nversion = \"0.0.0\"\n\n\
                    [[package]]\nname = \"libm\"\nversion = \"0.2.16\"\nsource = \"registry\"\n";
        assert_eq!(
            packages(lock),
            BTreeSet::from([("libm".into(), "0.2.16".into())])
        );
    }
}
