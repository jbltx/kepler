//! Where `unsafe` may be. Each file that has it is in `gates/rules/unsafe.txt`, with how often the
//! word may be there and the gate that runs it. A new one fails `rules`.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use proc_macro2::{TokenStream, TokenTree};

use crate::{Result, rules::name};

pub const LIST: &str = "gates/rules/unsafe.txt";

/// What runs the code of a line, so that a bug in it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// The nightly run tests its crate under miri: see `miri.rs`.
    Miri,
    /// The nightly run tests its crate with AddressSanitizer and LeakSanitizer: see `sanitizers.rs`.
    /// For calls into C or C++, which miri can't follow.
    Sanitizers,
    /// It is only built for wasm32, where the module can't reach past its own memory.
    Wasm32,
    /// Nothing runs it under a checker, such as a test's allocator. A reviewer reads it. Only for
    /// tests and our tools.
    Review,
}

impl Check {
    pub const ALL: [Self; 4] = [Self::Miri, Self::Sanitizers, Self::Wasm32, Self::Review];

    pub fn name(self) -> &'static str {
        match self {
            Self::Miri => "miri",
            Self::Sanitizers => "sanitizers",
            Self::Wasm32 => "wasm32",
            Self::Review => "review",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|check| check.name() == name)
    }
}

/// One line: how often a file may have the word, and what checks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Allowed {
    pub most: usize,
    pub check: Check,
}

/// By file.
pub type List = BTreeMap<String, Allowed>;

/// The lines `<file> <most> <check> # <reason>`.
pub fn parse(text: &str) -> Result<List> {
    let mut all = List::new();
    for line in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let bad = |why: &str| format!("{LIST}: {why}: {line}");
        let (what, reason) = line.split_once(" # ").ok_or_else(|| bad("no reason"))?;
        if reason.trim().is_empty() {
            return Err(bad("no reason"));
        }
        let [file, most, check] = what.split_whitespace().collect::<Vec<_>>()[..] else {
            return Err(bad("not `<file> <most> <check> # <reason>`"));
        };
        let most = most.parse().map_err(|_| bad("not a number"))?;
        let check = Check::parse(check).ok_or_else(|| {
            let all = Check::ALL.map(Check::name).join(", ");
            bad(&format!("the check is one of {all}"))
        })?;
        if all
            .insert(file.to_owned(), Allowed { most, check })
            .is_some()
        {
            return Err(bad("twice"));
        }
    }
    Ok(all)
}

/// The lines with the word `unsafe`: blocks, functions, traits, attributes and extern blocks. Not
/// in comments or strings.
pub fn lines(tokens: TokenStream) -> Vec<usize> {
    let mut found = vec![];
    for token in tokens {
        match token {
            TokenTree::Group(group) => found.extend(lines(group.stream())),
            TokenTree::Ident(word) if name(&word) == "unsafe" => {
                found.push(word.span().start().line);
            }
            _ => {}
        }
    }
    found
}

/// The closest of the crate folders that holds the file, and the file's path inside it.
fn crate_of<'a>(file: &'a Path, crates: &'a [PathBuf]) -> Option<(&'a Path, &'a Path)> {
    let folder = crates
        .iter()
        .filter(|folder| file.starts_with(folder) && file != folder.as_path())
        .max_by_key(|folder| folder.components().count())?;
    Some((folder, file.strip_prefix(folder).ok()?))
}

/// Why a file can't have this check, if it can't. `crates` are the folders with a `Cargo.toml`.
fn misplaced(file: &str, check: Check, crates: &[PathBuf]) -> Option<String> {
    let path = Path::new(file);
    let inside = crate_of(path, crates);
    match check {
        Check::Wasm32 => None,
        // `--lib`: not the tests, examples, benchmarks or programs of the crate.
        Check::Miri => {
            let in_lib = inside.is_some_and(|(_, file)| {
                file.starts_with("src")
                    && !file.starts_with("src/bin")
                    && file != Path::new("src/main.rs")
            });
            (!in_lib).then(|| {
                "miri runs only the unit tests of a library, the files in its `src`".into()
            })
        }
        // `--lib --tests` of each folder, not of a crate inside it, nor its examples or benchmarks.
        Check::Sanitizers => {
            let all = crate::sanitizers::CRATES;
            let tested = inside.is_some_and(|(folder, file)| {
                all.iter().any(|tested| folder == Path::new(tested))
                    && (file.starts_with("src") || file.starts_with("tests"))
            });
            (!tested).then(|| {
                format!(
                    "the sanitizers test only `src` and `tests` of {}",
                    all.join(", ")
                )
            })
        }
        // Code that a game runs needs a gate that runs it too.
        Check::Review => {
            let ours = ["xtask", "gates"]
                .iter()
                .any(|folder| path.starts_with(folder));
            let test = path.components().any(|c| c.as_os_str() == "tests");
            (!ours && !test).then(|| {
                "only tests, `xtask` and `gates` can leave it to a reviewer. Use miri, or the \
                 sanitizers for a call into C or C++"
                    .into()
            })
        }
    }
}

/// The folders of the crates with a file for this check: the closest folder with a `Cargo.toml`,
/// in the checkout at `root`.
pub fn crates(list: &List, check: Check, root: &Path) -> Vec<String> {
    let files = list.iter().filter(|(_, allowed)| allowed.check == check);
    let mut all: Vec<String> = files
        .filter_map(|(file, _)| {
            let parents = Path::new(file).ancestors().skip(1);
            let mut parents =
                parents.filter(|folder| root.join(folder).join("Cargo.toml").is_file());
            Some(parents.next()?.display().to_string())
        })
        .collect();
    all.sort();
    all.dedup();
    all
}

/// Compares the sources with the list. A file with fewer than its number only gets a note, so that
/// taking `unsafe` out doesn't wait for a change in `gates/`. `crates` are the folders with a
/// `Cargo.toml`.
pub fn check(
    list: &List,
    all: &[(PathBuf, String)],
    crates: &[PathBuf],
    problems: &mut Vec<String>,
) -> Result {
    let mut left = list.clone();
    for (file, text) in all {
        let key = file.display().to_string();
        let tokens = text.parse().map_err(|e| format!("{key}: not Rust: {e}"))?;
        let found = lines(tokens);
        let allowed = left.remove(&key);
        if found.is_empty() {
            if allowed.is_some() {
                println!("{LIST}: not needed any more: {key}");
            }
            continue;
        }
        let Some(allowed) = allowed else {
            problems.push(format!(
                "{key}:{}: `unsafe` in a file that {LIST} doesn't list. Write it without, or add \
                 the file there with the gate that runs it and why it is sound: that loosens a \
                 gate, so it needs `gate-review`",
                found[0]
            ));
            continue;
        };
        if found.len() > allowed.most {
            problems.push(format!(
                "{key}: `unsafe` {} times, and {LIST} allows {}. Write the new one without, or \
                 raise the number with `gate-review`",
                found.len(),
                allowed.most
            ));
        } else if found.len() < allowed.most {
            println!("{LIST}: {key} needs only {}", found.len());
        }
        if let Some(why) = misplaced(&key, allowed.check, crates) {
            let check = allowed.check.name();
            problems.push(format!("{LIST}: {key} can't be for {check}: {why}"));
        }
    }
    for key in left.keys() {
        println!("{LIST}: not needed any more: {key}");
    }
    Ok(())
}

/// What a change to the list loosens: a new file, a higher number, or another check.
pub fn looser(before: &List, now: &List) -> Vec<String> {
    let mut found = vec![];
    for (file, new) in now {
        match before.get(file) {
            None => found.push(format!("{file} is new")),
            Some(old) => {
                if new.most > old.most {
                    found.push(format!("{file}: {} to {}", old.most, new.most));
                }
                if new.check != old.check {
                    let (old, new) = (old.check.name(), new.check.name());
                    found.push(format!("{file}: {old} to {new}"));
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<usize> {
        lines(text.parse().unwrap())
    }

    #[test]
    fn finds_every_kind_of_unsafe() {
        for text in [
            "fn f() { unsafe { g() } }",
            "unsafe fn f() {}",
            "unsafe impl Send for A {}",
            "unsafe trait A {}",
            "#[unsafe(no_mangle)] fn f() {}",
            "unsafe extern \"C\" { fn f(); }",
            "m! { unsafe { g() } }",
            "fn f() { let x = (unsafe { g() }); }",
        ] {
            assert_eq!(found(text), [1], "{text}");
        }
        assert_eq!(found("fn f() {\n\n    unsafe { g() }\n}"), [3]);
        for text in [
            "// unsafe { g() }",
            "/* unsafe */ fn f() {}",
            "/// # Safety\n/// Not `unsafe`.\nfn f() {}",
            "const A: &str = \"unsafe { g() }\";",
            "#![forbid(unsafe_code)]",
            "fn not_unsafe() {}",
        ] {
            assert!(found(text).is_empty(), "{text}");
        }
    }

    fn list(text: &str) -> List {
        parse(text).unwrap()
    }

    fn problems(list_text: &str, files: &[(&str, &str)]) -> Vec<String> {
        let all: Vec<(PathBuf, String)> = files
            .iter()
            .map(|(file, text)| (PathBuf::from(file), (*text).to_owned()))
            .collect();
        // The folders of crates, as `rules` finds them, with crates inside crates.
        let crates = [
            "",
            "a",
            "x",
            "xtask",
            "sdk",
            "sdk/tests/engine",
            "crates/sim/physics",
        ];
        let crates: Vec<PathBuf> = crates.iter().map(PathBuf::from).collect();
        let mut problems = vec![];
        check(&list(list_text), &all, &crates, &mut problems).unwrap();
        problems
    }

    #[test]
    fn a_new_unsafe_fails() {
        let code = "fn f() {\n    unsafe { g() }\n}";
        let said = problems("", &[("a/src/lib.rs", code)]);
        let [said] = &said[..] else {
            panic!("{said:?}")
        };
        assert!(
            said.starts_with("a/src/lib.rs:2: `unsafe` in a file that"),
            "{said}"
        );
        assert!(said.contains("gate-review"), "{said}");

        let listed = "a/src/lib.rs 1 miri # A reason.";
        let two = "fn f() { unsafe { g() } }\nfn h() { unsafe { g() } }";
        let said = problems(listed, &[("a/src/lib.rs", two)]);
        let [said] = &said[..] else {
            panic!("{said:?}")
        };
        assert!(said.contains("`unsafe` 2 times, and"), "{said}");
    }

    #[test]
    fn the_list_allows_as_many_as_it_says() {
        let code = "unsafe fn f() {}\nfn g() { unsafe { f() } }";
        let listed = "a/src/lib.rs 2 miri # A reason.\nb.rs 3 miri # Gone.";
        assert!(problems(listed, &[("a/src/lib.rs", code)]).is_empty());
        // Fewer is fine. The list only gets a note.
        assert!(problems(listed, &[("a/src/lib.rs", "unsafe fn f() {}")]).is_empty());
        assert!(problems("", &[("a/src/lib.rs", "fn f() {}")]).is_empty());
    }

    #[test]
    fn each_check_has_its_places() {
        assert!(crate::sanitizers::CRATES.contains(&"sdk"));
        for (file, check) in [
            ("sdk/src/a.rs", "sanitizers"),
            ("sdk/tests/a.rs", "sanitizers"),
            ("x/src/a.rs", "miri"),
            ("x/src/a/b.rs", "miri"),
            ("sdk/tests/engine/src/lib.rs", "miri"),
            ("x/src/a.rs", "wasm32"),
            ("x/tests/a.rs", "review"),
            ("xtask/src/a.rs", "review"),
        ] {
            let line = format!("{file} 1 {check} # A reason.");
            assert!(
                problems(&line, &[(file, "unsafe fn f() {}")]).is_empty(),
                "{line}"
            );
        }
        for (file, check, why) in [
            ("x/src/a.rs", "sanitizers", "the sanitizers test only"),
            // A crate inside a tested one has its own tests, which the sanitizers don't run.
            (
                "sdk/tests/engine/src/lib.rs",
                "sanitizers",
                "the sanitizers test only",
            ),
            (
                "sdk/examples/a.rs",
                "sanitizers",
                "the sanitizers test only",
            ),
            ("sdk/benches/a.rs", "sanitizers", "the sanitizers test only"),
            // Miri runs `--lib`, and nothing else of a crate.
            ("x/tests/a.rs", "miri", "miri runs only the unit tests"),
            ("x/examples/a.rs", "miri", "miri runs only the unit tests"),
            ("x/benches/a.rs", "miri", "miri runs only the unit tests"),
            ("x/src/main.rs", "miri", "miri runs only the unit tests"),
            ("x/src/bin/a.rs", "miri", "miri runs only the unit tests"),
            (
                "sdk/tests/engine/tests/a.rs",
                "miri",
                "miri runs only the unit tests",
            ),
            ("x/src/a.rs", "review", "only tests, `xtask` and `gates`"),
            (
                "x/src/tests.rs",
                "review",
                "only tests, `xtask` and `gates`",
            ),
        ] {
            let line = format!("{file} 1 {check} # A reason.");
            let said = problems(&line, &[(file, "unsafe fn f() {}")]);
            let [said] = &said[..] else {
                panic!("{said:?}")
            };
            assert!(
                said.contains(&format!("can't be for {check}: {why}")),
                "{said}"
            );
        }
    }

    #[test]
    fn miri_tests_the_crates_of_its_files() {
        // Files of this checkout, so that their `Cargo.toml` is there.
        let list = list(
            "crates/sim/ecs/src/lib.rs 1 miri # A.\ncrates/sim/ecs/src/world.rs 1 miri # B.\n\
             crates/sim/math/src/lib.rs 1 review # C.\nxtask/src/main.rs 1 miri # D.",
        );
        let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("..");
        assert_eq!(
            crates(&list, Check::Miri, &root),
            ["crates/sim/ecs", "xtask"]
        );
        assert_eq!(crates(&list, Check::Review, &root), ["crates/sim/math"]);
    }

    #[test]
    fn refuses_a_bad_line() {
        for text in [
            "a.rs 1 review",
            "a.rs 1 review # ",
            "a.rs review # A reason.",
            "a.rs x review # A reason.",
            "a.rs 1 maybe # A reason.",
            "a.rs 1 review # A.\na.rs 2 review # B.",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
        let all = list("# A comment.\n\na.rs 2 miri # Why.\n");
        let want = Allowed {
            most: 2,
            check: Check::Miri,
        };
        assert_eq!(all, List::from([("a.rs".into(), want)]));
    }

    #[test]
    fn more_room_loosens_and_less_does_not() {
        let before = list("a.rs 2 miri # A.\nb.rs 1 review # B.");
        assert!(looser(&before, &list("a.rs 1 miri # Fewer.")).is_empty());
        let said = looser(&before, &list("a.rs 3 review # A.\nc.rs 1 review # C."));
        assert_eq!(
            said,
            ["a.rs: 2 to 3", "a.rs: miri to review", "c.rs is new"]
        );
    }

    /// The real list fits the real sources, or `rules` would fail on `main`.
    #[test]
    fn the_list_reads() {
        let text = std::fs::read_to_string(
            PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
                .join("..")
                .join(LIST),
        )
        .unwrap();
        assert!(!parse(&text).unwrap().is_empty());
    }
}
