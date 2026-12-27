//! Finds `thread::sleep` in tests. A test that sleeps guesses how long something takes, and a busy
//! machine proves it wrong. Tests wait for the event itself instead.
//!
//! Like the other rules, it reads tokens, not Rust.

use std::path::{Path, PathBuf};

use proc_macro2::{TokenStream, TokenTree};

use crate::{
    Result,
    rules::{is_mark, name},
};

/// A line that sleeps, and the function around it.
type Sleep = (usize, String);

/// The files, with their sleeps in test code.
pub fn in_tests(files: &[(PathBuf, String)]) -> Result<Vec<(PathBuf, Vec<Sleep>)>> {
    let mut sources = vec![];
    // Modules that only a test build has, as paths without `.rs`.
    let mut modules = vec![];
    for (file, text) in files {
        let tokens: TokenStream = text
            .parse()
            .map_err(|e| format!("{}: not Rust: {e}", file.display()))?;
        let mut scan = Scan::default();
        scan.tokens(tokens.clone(), false, "");
        let folder = module_folder(file);
        modules.extend(scan.modules.iter().map(|module| folder.join(module)));
        sources.push((file, tokens));
    }
    let is_test = |file: &Path| {
        file.components()
            .any(|part| part.as_os_str() == "tests" || part.as_os_str() == "tests.rs")
            || modules
                .iter()
                .any(|module| file.with_extension("") == *module || file.starts_with(module))
    };
    Ok(sources
        .into_iter()
        .map(|(file, tokens)| {
            let mut scan = Scan::default();
            scan.tokens(tokens, is_test(file), "");
            (file.clone(), scan.sleeps)
        })
        .collect())
}

/// Where the modules of a file are.
fn module_folder(file: &Path) -> PathBuf {
    let folder = file.parent().unwrap_or(Path::new(""));
    match file.file_stem().and_then(|stem| stem.to_str()) {
        Some("lib" | "main" | "mod") | None => folder.into(),
        Some(stem) => folder.join(stem),
    }
}

#[derive(Default)]
struct Scan {
    sleeps: Vec<Sleep>,
    /// The names in `#[cfg(test)] mod name;`.
    modules: Vec<String>,
}

impl Scan {
    fn tokens(&mut self, tokens: TokenStream, mut in_test: bool, function: &str) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        // What the item that starts here is.
        let (mut test_item, mut item_function) = (false, None);
        let mut at = 0;
        while let Some(token) = tokens.get(at) {
            let after = |mark| at > 0 && is_mark(&tokens[at - 1], mark);
            let next_name = || match tokens.get(at + 1) {
                Some(TokenTree::Ident(word)) => Some(name(word)),
                _ => None,
            };
            match token {
                TokenTree::Punct(mark) if mark.as_char() == '#' => {
                    let inner = tokens.get(at + 1).is_some_and(|t| is_mark(t, '!'));
                    let place = at + 1 + usize::from(inner);
                    if let Some(TokenTree::Group(group)) = tokens.get(place) {
                        let marks = is_for_tests(group.stream());
                        if inner {
                            in_test |= marks;
                        } else {
                            test_item |= marks;
                        }
                        at = place;
                    }
                }
                TokenTree::Punct(mark) if mark.as_char() == ';' => {
                    (test_item, item_function) = (false, None);
                }
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
                TokenTree::Group(group) => {
                    let function = item_function.as_deref().unwrap_or(function);
                    self.tokens(group.stream(), in_test || test_item, function);
                    // The parameters of a function don't end it, its body does.
                    if group.delimiter() == proc_macro2::Delimiter::Brace {
                        (test_item, item_function) = (false, None);
                    }
                }
                TokenTree::Ident(word) => match name(word).as_str() {
                    "fn" => item_function = next_name().or(item_function),
                    "mod" if test_item && tokens.get(at + 2).is_some_and(|t| is_mark(t, ';')) => {
                        self.modules.extend(next_name());
                    }
                    // `body.sleep()` is something else.
                    "sleep" | "sleep_ms" | "sleep_until"
                        if (in_test || test_item) && !after('.') =>
                    {
                        let line = word.span().start().line;
                        self.sleeps.push((line, function.to_owned()));
                    }
                    _ => {}
                },
            }
            at += 1;
        }
    }
}

/// Whether an attribute is `test`, one like `tokio::test`, or a `cfg` that needs `test`.
fn is_for_tests(attribute: TokenStream) -> bool {
    let mut last = String::new();
    for token in attribute {
        match token {
            TokenTree::Ident(word) => last = name(&word),
            TokenTree::Group(group) if last == "cfg" => return names_test(group.stream()),
            TokenTree::Punct(mark) if mark.as_char() == ':' => {}
            _ => break,
        }
    }
    last == "test"
}

/// Whether a condition names `test`, but not as `not(test)`.
fn names_test(condition: TokenStream) -> bool {
    let mut last = String::new();
    condition.into_iter().any(|token| match token {
        TokenTree::Ident(word) => {
            last = name(&word);
            last == "test"
        }
        TokenTree::Group(group) => last != "not" && names_test(group.stream()),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(files: &[(&str, &str)]) -> Vec<(String, usize, String)> {
        let files: Vec<_> = files
            .iter()
            .map(|(file, text)| (file.into(), (*text).to_owned()))
            .collect();
        let mut all = vec![];
        for (file, sleeps) in in_tests(&files).unwrap() {
            for (line, function) in sleeps {
                all.push((file.display().to_string(), line, function));
            }
        }
        all
    }

    #[test]
    fn finds_a_sleep_in_test_code() {
        for (file, text) in [
            ("a/tests/b.rs", "fn f() {\n std::thread::sleep(LONG); }"),
            ("a/tests/b/mod.rs", "fn f() {\n thread::sleep_ms(5) }"),
            ("a/src/tests.rs", "fn f() {\n m!(thread::sleep(LONG)); }"),
            ("a/src/b.rs", "#[test] fn f() {\n sleep(LONG); }"),
            (
                "a/src/b.rs",
                "#[tokio::test] async fn f() {\n time::sleep(LONG).await; }",
            ),
            (
                "a/src/b.rs",
                "#[cfg(test)] mod t { use a::{b}; impl A { fn f(x: u8) -> [u8; 2] {\n sleep(LONG); } } }",
            ),
            (
                "a/src/b.rs",
                "#[cfg(all(unix, test))]\n#[inline] fn f() { thread::sleep(LONG); }",
            ),
            (
                "a/src/b.rs",
                "#![cfg(test)]\nfn f() { if a { thread::r#sleep(LONG); } }",
            ),
        ] {
            assert_eq!(
                found(&[(file, text)]),
                [(file.into(), 2, "f".into())],
                "{text}"
            );
        }
    }

    #[test]
    fn a_module_only_for_tests_is_test_code() {
        let code = "fn f() { thread::sleep(LONG); }";
        let files = [
            ("a/src/lib.rs", "#[cfg(test)] mod help; mod other;"),
            ("a/src/help.rs", code),
            ("a/src/help/more.rs", code),
            ("a/src/other.rs", "#[cfg(test)] pub(crate) mod deep;"),
            ("a/src/other/deep.rs", code),
            ("a/src/other/real.rs", code),
        ];
        let names: Vec<String> = found(&files).into_iter().map(|(file, ..)| file).collect();
        assert_eq!(
            names,
            ["a/src/help.rs", "a/src/help/more.rs", "a/src/other/deep.rs"]
        );
    }

    #[test]
    fn leaves_other_code_alone() {
        for text in [
            "fn f() { thread::sleep(LONG); }",
            "#[cfg(not(test))] fn f() { thread::sleep(LONG); }",
            "#[cfg(test)] use a::b; fn f() { thread::sleep(LONG); }",
            "#[test] fn t() {} fn f() { thread::sleep(LONG); }",
            "#[test] fn t() { body.sleep(); run(\"sleep\"); /* thread::sleep */ }",
        ] {
            assert_eq!(found(&[("a/src/b.rs", text)]), [], "{text}");
        }
    }
}
