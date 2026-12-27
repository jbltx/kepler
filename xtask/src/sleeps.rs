//! Finds `thread::sleep` in tests. A test that sleeps guesses how long something takes, and a busy
//! machine proves it wrong. Tests wait for the event itself instead.
//!
//! Like the other rules, it reads tokens, not Rust.

use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
};

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use crate::{
    Result,
    rules::{is_mark, name},
};

/// The functions that sleep, in `std` and in `tokio`.
const SLEEPS: [&str; 3] = ["sleep", "sleep_ms", "sleep_until"];

/// A line that sleeps, and the function around it.
type Sleep = (usize, String);

/// The files, with their sleeps in test code.
pub fn in_tests(files: &[(PathBuf, String)]) -> Result<Vec<(PathBuf, Vec<Sleep>)>> {
    let mut sources = vec![];
    for (file, text) in files {
        let tokens: TokenStream = text
            .parse()
            .map_err(|e| format!("{}: not Rust: {e}", file.display()))?;
        sources.push((file, tokens));
    }
    // Modules that only tests use, as paths without `.rs`.
    let mut modules = BTreeSet::new();
    loop {
        let known = modules.len();
        let mut found = vec![];
        let mut more = vec![];
        for (file, tokens) in &sources {
            let mut scan = Scan::new(file);
            let place = Place {
                in_test: is_test(file, &modules),
                ..Place::default()
            };
            scan.tokens(tokens.clone(), &place);
            more.append(&mut scan.modules);
            found.push(((*file).clone(), scan.sleeps()));
        }
        modules.extend(more);
        // A new one can name others.
        if modules.len() == known {
            return Ok(found);
        }
    }
}

fn is_test(file: &Path, modules: &BTreeSet<PathBuf>) -> bool {
    file.components()
        .any(|part| part.as_os_str() == "tests" || part.as_os_str() == "tests.rs")
        || modules
            .iter()
            .any(|module| file.with_extension("") == *module || file.starts_with(module))
}

/// Where the modules of a file are.
fn module_folder(file: &Path) -> PathBuf {
    let folder = file.parent().unwrap_or(Path::new(""));
    match file.file_stem().and_then(|stem| stem.to_str()) {
        Some("lib" | "main" | "mod") | None => folder.into(),
        Some(stem) => folder.join(stem),
    }
}

/// What is around some tokens.
#[derive(Clone, Default)]
struct Place {
    in_test: bool,
    /// In the braces of a `use`.
    in_use: bool,
    function: String,
    /// The inline modules, as a path.
    inline: PathBuf,
}

/// What the item that starts here is.
#[derive(Default)]
struct Item {
    test: bool,
    is_use: bool,
    function: Option<String>,
    module: Option<String>,
    /// From `#[path = "..."]`.
    path: Option<String>,
}

struct Scan<'a> {
    file: &'a Path,
    found: Vec<(Sleep, Reference)>,
    /// The files of modules that only tests use, without `.rs`.
    modules: Vec<PathBuf>,
    /// The names of sleeps that a `use` brings in.
    imported: BTreeSet<String>,
    /// The names that this file gives to functions and variables of its own.
    declared: BTreeSet<String>,
}

/// How the code names a sleep.
enum Reference {
    /// With a path, or in a `use` that gives it another name.
    Clear,
    /// Only its name. The rest of the file says what that is.
    Bare { name: String, is_call: bool },
}

impl<'a> Scan<'a> {
    fn new(file: &'a Path) -> Self {
        Self {
            file,
            found: vec![],
            modules: vec![],
            imported: BTreeSet::new(),
            declared: BTreeSet::new(),
        }
    }

    /// Without the names that mean something else in this file.
    fn sleeps(self) -> Vec<Sleep> {
        let sleeps = |reference: &Reference| match reference {
            Reference::Clear => true,
            Reference::Bare { name, is_call } => {
                self.imported.contains(name) || *is_call && !self.declared.contains(name)
            }
        };
        self.found
            .into_iter()
            .filter(|(_, reference)| sleeps(reference))
            .map(|(sleep, _)| sleep)
            .collect()
    }

    fn tokens(&mut self, tokens: TokenStream, place: &Place) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let mut place = place.clone();
        let mut item = Item::default();
        let mut at = 0;
        while let Some(token) = tokens.get(at) {
            match token {
                TokenTree::Punct(mark) if mark.as_char() == '#' => {
                    let inner = tokens.get(at + 1).is_some_and(|t| is_mark(t, '!'));
                    let group = at + 1 + usize::from(inner);
                    if let Some(TokenTree::Group(attribute)) = tokens.get(group) {
                        let marks = is_for_tests(attribute.stream());
                        if inner {
                            place.in_test |= marks;
                        } else {
                            item.test |= marks;
                            item.path = path_of(attribute.stream()).or(item.path);
                        }
                        at = group;
                    }
                }
                TokenTree::Punct(mark) if mark.as_char() == ';' => item = Item::default(),
                TokenTree::Punct(mark) if mark.as_char() == '*' => {
                    // `use std::thread::*`
                    if (place.in_use || item.is_use)
                        && matches!(before_path(&tokens, at), Some(from) if from == "thread" || from == "time")
                    {
                        self.imported.extend(SLEEPS.map(str::to_owned));
                    }
                }
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
                TokenTree::Group(group) => {
                    let mut inside = place.clone();
                    inside.in_test |= item.test;
                    inside.in_use |= item.is_use;
                    if let Some(function) = &item.function {
                        inside.function.clone_from(function);
                    }
                    inside.inline.extend(&item.module);
                    self.tokens(group.stream(), &inside);
                    // The parameters of a function don't end it, its body does. A `use` ends at `;`.
                    if group.delimiter() == Delimiter::Brace && !item.is_use {
                        item = Item::default();
                    }
                }
                TokenTree::Ident(word) => match name(word).as_str() {
                    "fn" => item.function = ident(&tokens, at + 1).or(item.function),
                    // Not the `use<'a>` of a type.
                    "use" => item.is_use = !tokens.get(at + 1).is_some_and(|t| is_mark(t, '<')),
                    "mod" => {
                        item.module = ident(&tokens, at + 1);
                        if (place.in_test || item.test)
                            && tokens.get(at + 2).is_some_and(|t| is_mark(t, ';'))
                        {
                            self.module(&item, &place.inline);
                        }
                    }
                    sleep if SLEEPS.contains(&sleep) => {
                        let is_use = place.in_use || item.is_use;
                        if let Some(reference) = self.reference(&tokens, at, sleep, is_use)
                            && (place.in_test || item.test)
                        {
                            let line = word.span().start().line;
                            self.found.push(((line, place.function.clone()), reference));
                        }
                    }
                    _ => {}
                },
            }
            at += 1;
        }
    }

    /// Adds the file of `mod name;`.
    fn module(&mut self, item: &Item, inline: &Path) {
        let folder = module_folder(self.file).join(inline);
        let file = match (&item.path, &item.module) {
            // Outside of inline modules, it starts at the folder of the file.
            (Some(path), _) if inline.as_os_str().is_empty() => self.file.with_file_name(path),
            (Some(path), _) => folder.join(path),
            (None, Some(name)) => folder.join(name),
            (None, None) => return,
        };
        let mut clean = PathBuf::new();
        for part in file.components() {
            match part {
                Component::ParentDir => {
                    clean.pop();
                }
                Component::CurDir => {}
                _ => clean.push(part),
            }
        }
        self.modules.push(clean.with_extension(""));
    }

    /// What the name of a sleep stands for, if that may be a function that sleeps. Remembers what the
    /// file imports and declares.
    fn reference(
        &mut self,
        tokens: &[TokenTree],
        at: usize,
        name: &str,
        is_use: bool,
    ) -> Option<Reference> {
        if is_use {
            if ident(tokens, at + 1).is_some_and(|word| word == "as") {
                // Nothing finds the new name, so the import counts.
                return Some(Reference::Clear);
            }
            self.imported.insert(name.to_owned());
            return None;
        }
        let previous = at.checked_sub(1).and_then(|at| tokens.get(at));
        let next = tokens.get(at + 1);
        // A module, a field with its value, a macro or `sleep != 1`.
        if next.is_some_and(|t| is_mark(t, ':') || is_mark(t, '!')) {
            return None;
        }
        // `body.sleep()` is something else, and `'sleep` too.
        if previous.is_some_and(|t| is_mark(t, '.') || is_mark(t, '\'')) {
            return None;
        }
        if previous.is_some_and(|t| is_mark(t, ':')) && at > 1 && is_mark(&tokens[at - 2], ':') {
            // `Body::sleep` and `<Body as Rest>::sleep` belong to a type.
            let is_type = at > 2 && is_mark(&tokens[at - 3], '>')
                || before_path(tokens, at).is_some_and(|word| word.starts_with(char::is_uppercase));
            return (!is_type).then_some(Reference::Clear);
        }
        match previous {
            Some(TokenTree::Ident(word)) if word == "fn" => {
                // A method doesn't hide a function.
                if !is_method(&tokens[at + 1..]) {
                    self.declared.insert(name.to_owned());
                }
                return None;
            }
            Some(TokenTree::Ident(word)) if word == "let" || word == "mut" => {
                self.declared.insert(name.to_owned());
                return None;
            }
            _ => {}
        }
        let is_call = matches!(next, Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Parenthesis);
        Some(Reference::Bare {
            name: name.to_owned(),
            is_call,
        })
    }
}

/// The word at a place.
fn ident(tokens: &[TokenTree], at: usize) -> Option<String> {
    match tokens.get(at) {
        Some(TokenTree::Ident(word)) => Some(name(word)),
        _ => None,
    }
}

/// `a`, if `a::` stands before a place.
fn before_path(tokens: &[TokenTree], at: usize) -> Option<String> {
    ident(tokens, at.checked_sub(3)?)
}

/// Whether the parameters that come next have a `self`.
fn is_method(tokens: &[TokenTree]) -> bool {
    let parameters = tokens.iter().find_map(|token| match token {
        TokenTree::Group(group) => Some(group.stream()),
        _ => None,
    });
    parameters.is_some_and(|all| {
        all.into_iter()
            .any(|token| matches!(token, TokenTree::Ident(word) if word == "self"))
    })
}

/// The file in `path = "file"`.
fn path_of(attribute: TokenStream) -> Option<String> {
    let tokens: Vec<TokenTree> = attribute.into_iter().collect();
    match tokens.as_slice() {
        [TokenTree::Ident(word), equals, TokenTree::Literal(file)]
            if word == "path" && is_mark(equals, '=') =>
        {
            Some(file.to_string().trim_matches('"').to_owned())
        }
        _ => None,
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
    fn a_module_in_a_test_module_is_test_code() {
        let code = "fn f() { thread::sleep(LONG); }";
        let files = [
            (
                "a/src/lib.rs",
                "#[cfg(test)] mod unit { mod helpers; mod deep { mod er; } } mod real { mod code; }",
            ),
            ("a/src/unit/helpers.rs", code),
            ("a/src/unit/deep/er.rs", code),
            ("a/src/helpers.rs", code),
            ("a/src/real/code.rs", code),
            ("a/src/b.rs", "#[cfg(test)] mod unit { mod helpers; }"),
            ("a/src/b/unit/helpers.rs", code),
        ];
        let names: Vec<String> = found(&files).into_iter().map(|(file, ..)| file).collect();
        assert_eq!(
            names,
            [
                "a/src/unit/helpers.rs",
                "a/src/unit/deep/er.rs",
                "a/src/b/unit/helpers.rs"
            ]
        );
    }

    #[test]
    fn a_module_with_a_path_is_test_code() {
        let code = "fn f() { thread::sleep(LONG); }";
        let files = [
            ("a/src/b.rs", "#[cfg(test)] #[path = \"help/c.rs\"] mod d;"),
            ("a/src/help/c.rs", code),
            ("a/tests/e.rs", "#[path = \"../examples/f.rs\"] mod f;"),
            // It names another one in turn.
            (
                "a/examples/f.rs",
                "#[path = \"../../b/examples/g.rs\"] mod g;",
            ),
            ("b/examples/g.rs", code),
            ("b/examples/h.rs", code),
        ];
        let names: Vec<String> = found(&files).into_iter().map(|(file, ..)| file).collect();
        assert_eq!(names, ["a/src/help/c.rs", "b/examples/g.rs"]);
    }

    #[test]
    fn an_imported_sleep_counts_where_it_is_used() {
        for text in [
            "use std::thread::sleep;\n#[test] fn f() {\n sleep(LONG); }",
            "use std::{thread::{self, sleep}};\n#[test] fn f() {\n run(sleep); }",
            "use std::thread::*;\n#[test] fn f() {\n run(sleep); }",
            // Neither a method nor a field hides the function.
            "struct A { sleep: bool }\nimpl A { fn sleep(&self) {} } #[test] fn f() {\n sleep(LONG); }",
            "use std::thread as t;\n#[test] fn f() {\n t::sleep(LONG); }",
        ] {
            assert_eq!(
                found(&[("a/src/b.rs", text)]),
                [("a/src/b.rs".into(), 3, "f".into())],
                "{text}"
            );
            // Also if all of it is test code, with the import.
            assert_eq!(found(&[("a/tests/b.rs", text)]).len(), 1, "{text}");
        }
        // Its new name can be anything, so the import counts.
        for import in ["thread::sleep as nap", "thread::{self, sleep as nap}"] {
            let text = format!("use std::{import}; fn f() {{ nap(LONG); }}");
            assert_eq!(found(&[("a/tests/b.rs", &text)]).len(), 1, "{text}");
        }
    }

    #[test]
    fn other_things_can_have_the_name() {
        for text in [
            "#[test] fn sleep() {}",
            "#[test] fn t() { let sleep = false; assert!(!sleep); if sleep != true {} }",
            "#[test] fn t() { let mut sleep = 1; sleep += 1; }",
            "fn sleep(body: Body) {} #[test] fn t() { sleep(body); run(sleep); }",
            "#[test] fn t() { let sleep = |body| (); sleep(body); }",
            "#[test] fn t() { Body::sleep(b); <Body as Rest>::sleep(b); Self::sleep(); }",
            "#[test] fn t() { let Pose { sleep, .. } = pose; f(Pose { sleep: true }); }",
            "#[test] fn t() { 'sleep: loop { break 'sleep; } }",
            "#[cfg(test)] mod sleep { fn f(sleep: bool) -> bool { sleep } }",
            "#[test] fn t() { sleep::wake(); sleep!(1); }",
        ] {
            assert_eq!(found(&[("a/src/b.rs", text)]), [], "{text}");
        }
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
