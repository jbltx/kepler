//! Runs `tidy` on a real repository, with a small program in place of GitHub's.
#![cfg(unix)]

mod common;

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Knows the PRs of a commit from the file `<commit>`, and no other commit. Runs `<commit>.sh`
/// first, for what happens in the meantime.
const GH: &str = r#"#!/bin/sh
sha=${2%/pulls}
if [ -e "$PRS/${sha##*/}.sh" ]; then . "$PRS/${sha##*/}.sh"; fi
cat "$PRS/${sha##*/}" 2>/dev/null || { echo "No commit found (HTTP 422)" >&2; exit 1; }
"#;
/// Stops in the middle of a removal, as the real one does if Finder writes a file there: git has
/// forgotten the checkout, but a part of it is left. `rest.sh` then changes that part, and
/// `looks.sh` runs each time after `tidy` listed the files in it, with the number of the look in `n`.
/// `late.sh` runs once, when `tidy` has compared the files.
const GIT: &str = r#"#!/bin/sh
PATH=${PATH#*:}
hooks=${PRS%/prs}
if [ "$1 $2" = "worktree remove" ]; then
    cd "$3" || exit 1
    rm -r "$(git rev-parse --absolute-git-dir)" .gitignore
    touch .DS_Store docs/.DS_Store target/.DS_Store
    if [ -e "$hooks/rest.sh" ]; then . "$hooks/rest.sh"; fi
    echo "error: failed to delete '$3': Directory not empty" >&2
    exit 255
fi
git "$@" || exit
if [ "$1" = ls-tree ] && [ -e "$hooks/looks.sh" ]; then
    echo >>"$hooks/looks"
    n=$(($(wc -l <"$hooks/looks")))
    . "$hooks/looks.sh"
fi
if [ "$1" = hash-object ] && [ -e "$hooks/late.sh" ]; then
    mv "$hooks/late.sh" "$hooks/late"
    . "$hooks/late"
fi
"#;
const MERGED: &str =
    r#"[{"state":"closed","merged_at":"2026-01-01T00:00:00Z","base":{"ref":"main"}}]"#;
/// GitHub's answer for the last commit of PR 39, 1a052aa432d4eb71d1dce012d76d727def98713e, without
/// the other fields. A train merged that PR with its own, 55.
const LANDED: &str = r#"[{"number":55,"state":"closed","merged_at":"2026-12-26T20:02:37Z",
    "head":{"ref":"train/678fc920e9"},"base":{"ref":"main"}}]"#;

fn git(folder: &Path, args: &[&str]) -> String {
    let mut git = Command::new("git");
    git.arg("-C").arg(folder).args(args);
    for who in ["AUTHOR", "COMMITTER"] {
        git.env(format!("GIT_{who}_NAME"), "a");
        git.env(format!("GIT_{who}_EMAIL"), "a@localhost");
    }
    let out = git.output().unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("tidy-{name}"));
        let _ = fs::remove_dir_all(&root);
        for folder in ["bin", "prs"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        git(
            &root,
            &["init", "--quiet", "--bare", "-b", "main", "origin"],
        );
        git(&root, &["init", "--quiet", "-b", "main", "work"]);
        let this = Self { root };
        this.fake("gh", GH);
        let ignored = "/target\n/.claude/worktrees/\n/.claude/settings.local.json\nsecret\n";
        fs::write(this.main().join(".gitignore"), ignored).unwrap();
        this.commit(&this.main());
        let origin = this.root.join("origin");
        let add = ["remote", "add", "origin", origin.to_str().unwrap()];
        git(&this.main(), &add);
        git(&this.main(), &["push", "--quiet", "origin", "main"]);
        this
    }

    fn main(&self) -> PathBuf {
        self.root.join("work")
    }

    fn commit(&self, checkout: &Path) {
        git(checkout, &["add", "."]);
        let commit = ["-c", "commit.gpgsign=false", "commit", "--quiet"];
        git(
            checkout,
            &[&commit[..], &["--allow-empty", "-m", "a"]].concat(),
        );
    }

    /// An agent's checkout with a build and a commit, which is in these PRs.
    fn agent(&self, name: &str, prs: Option<&str>) -> PathBuf {
        let path = format!(".claude/worktrees/{name}");
        let add = ["worktree", "add", "--quiet", "-b", name, &path, "main"];
        git(&self.main(), &add);
        let checkout = self.main().join(path);
        fs::write(checkout.join(name), "").unwrap();
        self.commit(&checkout);
        fs::create_dir(checkout.join("target")).unwrap();
        fs::write(checkout.join("target/build"), "").unwrap();
        if let Some(prs) = prs {
            let head = git(&checkout, &["rev-parse", "HEAD"]);
            fs::write(self.root.join("prs").join(head), prs).unwrap();
        }
        checkout
    }

    /// Puts a small program in place of the real one.
    fn fake(&self, name: &str, script: &str) {
        common::program(&self.root.join("bin").join(name), script);
    }

    /// A checkout that an agent just got: its last commit is on `main` and in a merged PR.
    fn started(&self, name: &str) -> PathBuf {
        let checkout = self.agent(name, None);
        git(&checkout, &["reset", "--quiet", "--hard", "main"]);
        let head = git(&checkout, &["rev-parse", "HEAD"]);
        fs::write(self.root.join("prs").join(head), MERGED).unwrap();
        checkout
    }

    /// An agent's checkout with a folder, which git removes only in part.
    fn half_removed(&self, name: &str, rest: &str, looks: &str) -> PathBuf {
        fs::create_dir_all(self.main().join("docs")).unwrap();
        fs::write(self.main().join("docs/page"), "1").unwrap();
        self.commit(&self.main());
        self.fake("git", GIT);
        fs::write(self.root.join("rest.sh"), rest).unwrap();
        fs::write(self.root.join("looks.sh"), looks).unwrap();
        self.agent(name, Some(MERGED))
    }

    fn tidy(&self, from: &Path, args: &[&str]) -> String {
        let out = self.try_tidy(from, args);
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn try_tidy(&self, from: &Path, args: &[&str]) -> std::process::Output {
        let path = std::env::var("PATH").unwrap();
        let bin = self.root.join("bin");
        let mut tidy = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .arg("tidy")
            .args(args)
            .current_dir(from)
            .env("PATH", format!("{}:{path}", bin.display()))
            .env("PRS", self.root.join("prs"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while tidy.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(60) {
                tidy.kill().unwrap();
                tidy.wait().unwrap();
                panic!("`tidy` hangs");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        tidy.wait_with_output().unwrap()
    }
}

/// All cases at once, because each one mostly waits for other programs.
fn each<T: Sync>(cases: &[T], check: impl Fn(&T) + Sync) {
    std::thread::scope(|scope| {
        for case in cases {
            scope.spawn(|| check(case));
        }
    });
}

#[test]
fn only_merged_work_goes() {
    let fixture = Fixture::new("merged");
    let done = fixture.agent("done", Some(MERGED));
    let open = MERGED.replace('[', r#"[{"state":"open"},"#);
    let elsewhere = MERGED.replace("main", "other");
    let stay = [
        fixture.agent("open", Some(&open)),
        fixture.agent("elsewhere", Some(&elsewhere)),
        fixture.agent("refused", Some(r#"[{"state":"closed","merged_at":null}]"#)),
        fixture.agent("without-pr", Some("[]")),
        fixture.agent("not-pushed", None),
    ];
    let said = fixture.tidy(&fixture.main(), &["--dry-run"]);
    assert!(said.contains("would go") && done.exists(), "{said}");
    let said = fixture.tidy(&fixture.main(), &[]);
    assert!(!done.exists(), "{said}");
    for checkout in stay {
        assert!(checkout.join("target/build").exists(), "{said}");
    }
    // Its branch stays.
    git(&fixture.main(), &["rev-parse", "done"]);
}

#[test]
fn a_checkout_that_somebody_needs_stays() {
    let fixture = Fixture::new("needed");
    let agent = |name: &str| fixture.agent(name, Some(MERGED));
    let changed = agent("changed");
    fs::write(changed.join("changed"), "more").unwrap();
    let new = agent("new");
    fs::write(new.join("note"), "").unwrap();
    let ignored = agent("ignored");
    fs::write(ignored.join("secret"), "").unwrap();
    let locked = agent("locked");
    git(
        &fixture.main(),
        &["worktree", "lock", locked.to_str().unwrap()],
    );
    let current = agent("current");
    let used = agent("used");
    let mut program = Command::new("sleep")
        .arg("60")
        .current_dir(used.join("target"))
        .spawn()
        .unwrap();
    let started = fixture.started("started");
    // Not in the folder for agents.
    let own = fixture.root.join("own");
    git(
        &agent("moved"),
        &["worktree", "move", ".", own.to_str().unwrap()],
    );

    let said = fixture.tidy(&current, &[]);
    program.kill().unwrap();
    program.wait().unwrap();
    for checkout in [changed, new, ignored, locked, current, used, started, own] {
        assert!(checkout.exists(), "{}\n{said}", checkout.display());
    }
}

#[test]
fn a_copy_of_the_settings_can_go() {
    let fixture = Fixture::new("copy");
    let agents = ["same", "other"].map(|name| fixture.agent(name, Some(MERGED)));
    let settings = |checkout: &Path, text: &str| {
        fs::create_dir_all(checkout.join(".claude")).unwrap();
        fs::write(checkout.join(".claude/settings.local.json"), text).unwrap();
    };
    settings(&fixture.main(), "{}");
    settings(&agents[0], "{}");
    settings(&agents[1], "{ }");
    let said = fixture.tidy(&fixture.main(), &[]);
    assert!(!agents[0].exists() && agents[1].exists(), "{said}");
}

#[test]
fn work_that_a_train_merged_goes() {
    let fixture = Fixture::new("train");
    let landed = fixture.agent("landed", Some(LANDED));
    // GitHub could list the PR itself too, which it only calls closed.
    let itself = r#"[{"number":39,"state":"closed","merged_at":null,"base":{"ref":"main"}},"#;
    let both = fixture.agent("both", Some(&LANDED.replacen('[', itself, 1)));
    let said = fixture.tidy(&fixture.main(), &[]);
    assert!(!landed.exists() && !both.exists(), "{said}");
}

#[test]
fn a_checkout_that_somebody_just_took_stays() {
    let fixture = Fixture::new("taken");
    let pid = fixture.root.join("pid");
    // Each happens while `tidy` asks GitHub about that checkout.
    let program = format!("sleep 60 >/dev/null 2>&1 & echo $! >'{}'", pid.display());
    let agents = [
        ("commit", "git checkout --quiet -b next main"),
        ("branch", "git checkout --quiet -b other"),
        ("lock", "git worktree lock ."),
        ("ignored", "echo 1 >secret"),
        ("program", &program),
    ]
    .map(|(name, does)| {
        let checkout = fixture.agent(name, Some(MERGED));
        let head = git(&checkout, &["rev-parse", "HEAD"]);
        let script = format!("cd '{}' && {{ {does}\n}}\n", checkout.display());
        fs::write(fixture.root.join(format!("prs/{head}.sh")), script).unwrap();
        checkout
    });
    let said = fixture.tidy(&fixture.main(), &[]);
    let pid = fs::read_to_string(pid).unwrap();
    Command::new("kill").arg(pid.trim()).status().unwrap();
    for checkout in agents {
        assert!(checkout.exists(), "{}\n{said}", checkout.display());
    }
    // `tidy` got as far as GitHub for each, or this would test nothing.
    let main = fixture.main();
    git(&main, &["rev-parse", "next", "other"]);
    let secret = main.join(".claude/worktrees/ignored/secret");
    assert!(secret.exists(), "{said}");
}

#[test]
fn a_checkout_stays_if_git_cant_compare_it() {
    let fixture = Fixture::new("compare");
    let started = fixture.started("started");
    let broken = r#"#!/bin/sh
if [ "$1" = merge-base ]; then echo "fatal: broken" >&2; exit 128; fi
PATH=${PATH#*:} exec git "$@"
"#;
    fixture.fake("git", broken);
    let said = fixture.tidy(&fixture.main(), &[]);
    assert!(started.exists(), "{said}");
}

#[test]
fn an_old_origin_main_is_brought_up_to_date() {
    let fixture = Fixture::new("old");
    let main = fixture.main();
    // With this setting, `git fetch origin main` leaves `origin/main` as it is.
    let other = "+refs/heads/other:refs/remotes/origin/other";
    git(&main, &["config", "remote.origin.fetch", other]);
    let before = git(&main, &["rev-parse", "main"]);
    fixture.commit(&main);
    git(&main, &["push", "--quiet", "origin", "main"]);
    git(&main, &["update-ref", "refs/remotes/origin/main", &before]);
    let started = fixture.started("started");
    let said = fixture.tidy(&main, &[]);
    assert!(started.exists(), "{said}");
}

#[test]
fn nothing_goes_without_the_whole_history() {
    let fixture = Fixture::new("shallow");
    let main = fixture.main();
    let started = fixture.started("started");
    fixture.commit(&main);
    git(&main, &["push", "--quiet", "origin", "main"]);
    let url = format!("file://{}", fixture.root.join("origin").display());
    git(&main, &["remote", "set-url", "origin", &url]);
    git(&main, &["fetch", "--quiet", "--depth=1", "origin", "main"]);
    let out = fixture.try_tidy(&main, &[]);
    assert!(!out.status.success() && started.exists(), "{out:?}");
}

#[test]
fn only_small_plain_files_are_compared() {
    let fixture = Fixture::new("plain");
    let main = fixture.main();
    let pipe = fixture.root.join("pipe");
    let make_pipe = |path: &Path| {
        let made = Command::new("mkfifo").arg(path).status().unwrap();
        assert!(made.success());
    };
    make_pipe(&pipe);
    // To read a pipe that nobody writes to takes forever.
    let changed = fixture.agent("changed", Some(MERGED));
    fs::remove_file(changed.join("changed")).unwrap();
    make_pipe(&changed.join("changed"));
    let link = fixture.agent("link", Some(MERGED));
    std::os::unix::fs::symlink(&pipe, link.join("secret")).unwrap();
    let large = fixture.agent("large", Some(MERGED));
    fs::create_dir_all(large.join(".claude")).unwrap();
    for checkout in [&main, &large] {
        let file = fs::File::create(checkout.join(".claude/settings.local.json")).unwrap();
        file.set_len(2 * 1024 * 1024).unwrap();
    }
    // The other way round, the copy in the main checkout is only a link to this file.
    let source = fixture.agent("source", Some(MERGED));
    fs::write(source.join("secret"), "1").unwrap();
    std::os::unix::fs::symlink(source.join("secret"), main.join("secret")).unwrap();

    let said = fixture.tidy(&main, &[]);
    for checkout in [changed, link, large, source] {
        assert!(checkout.exists(), "{}\n{said}", checkout.display());
    }
}

#[test]
fn a_copy_behind_a_linked_folder_doesnt_count() {
    let fixture = Fixture::new("linked");
    let main = fixture.main();
    let agent = |name: &str, folder: &str| {
        let checkout = fixture.agent(name, Some(MERGED));
        fs::create_dir_all(checkout.join(folder)).unwrap();
        fs::write(checkout.join(folder).join("secret"), "1").unwrap();
        checkout
    };
    // In the main checkout, this folder is only a link to the agent's.
    let source = agent("source", "notes");
    std::os::unix::fs::symlink(source.join("notes"), main.join("notes")).unwrap();
    // Here it leads into the build folder of another agent, which goes after this one.
    let copy = agent("copy", "logs");
    let with_build = agent("with-build", "target/logs");
    std::os::unix::fs::symlink(with_build.join("target/logs"), main.join("logs")).unwrap();

    let said = fixture.tidy(&main, &[]);
    for file in [source.join("notes/secret"), copy.join("logs/secret")] {
        assert!(file.exists(), "{}\n{said}", file.display());
    }
}

#[test]
fn an_open_pr_on_a_later_page_counts() {
    let fixture = Fixture::new("pages");
    // The second page comes only if `tidy` asks for all. `gh` prints them in one list or in two.
    let open = r#"[{"state":"open"}]"#;
    let one_list = MERGED.replace(']', r#",{"state":"open"}]"#);
    let agents = [("one", one_list), ("two", format!("{MERGED}{open}"))].map(|(name, all)| {
        let checkout = fixture.agent(name, Some(MERGED));
        let head = git(&checkout, &["rev-parse", "HEAD"]);
        let script = format!("case \"$*\" in *--paginate*) echo '{all}'; exit;; esac\n");
        fs::write(fixture.root.join(format!("prs/{head}.sh")), script).unwrap();
        checkout
    });
    let said = fixture.tidy(&fixture.main(), &[]);
    for checkout in agents {
        assert!(checkout.exists(), "{}\n{said}", checkout.display());
    }
    assert_eq!(said.matches("its PR is open").count(), 2, "{said}");
}

#[test]
fn what_git_leaves_goes_too() {
    let fixture = Fixture::new("rest");
    let done = fixture.half_removed("done", "", "");
    let said = fixture.tidy(&fixture.main(), &[]);
    assert!(!done.exists() && said.contains("removed"), "{said}");
    // The rest of the folder for agents, and the main checkout, are as before.
    assert!(done.parent().unwrap().exists());
    assert!(fixture.main().join("docs/page").exists());
}

#[test]
fn what_git_leaves_stays_if_somebody_needs_it() {
    let changes = [
        ("new", "echo 1 >docs/note", "docs/note is only here"),
        ("changed", "echo 2 >docs/page", "docs/page is only here"),
        // Same content, but the commit has it elsewhere.
        (
            "moved",
            "mv docs/page docs/other",
            "docs/other is only here",
        ),
        (
            "nested",
            "mkdir docs/target; echo 1 >docs/target/a",
            "docs/target/a is only here",
        ),
        ("pointer", "echo 1 >.git", ".git is only here"),
        (
            "link",
            "ln -s ../../../docs shortcut",
            "shortcut is only here",
        ),
        (
            "build-link",
            "rm -r target; ln -s ../../../docs target",
            "target is only here",
        ),
        (
            "listed",
            "git -C ../../.. worktree add --quiet -f --detach \"$3/target/new\"",
            "Directory not empty",
        ),
        (
            "used",
            "sleep 60 >/dev/null 2>&1 & echo $! >\"$hooks/pid\"",
            "a program works in it",
        ),
        (
            "place",
            "cd ..; mv place \"$hooks/away\"; ln -s \"$hooks/away\" place",
            "a link leads to another place",
        ),
    ];
    each(&changes, |&(name, rest, why)| {
        let fixture = Fixture::new(&format!("rest-{name}"));
        let checkout = fixture.half_removed(name, rest, "");
        let said = fixture.tidy(&fixture.main(), &[]);
        if let Ok(pid) = fs::read_to_string(fixture.root.join("pid")) {
            Command::new("kill").arg(pid.trim()).status().unwrap();
        }
        assert!(said.contains(why), "{name}: {said}");
        // Nothing at all went, not even the build.
        assert!(checkout.join(name).exists(), "{name}: {said}");
        assert!(
            name == "build-link" || checkout.join("target/build").exists(),
            "{name}: {said}"
        );
        assert!(fixture.main().join("docs/page").exists(), "{name}: {said}");
    });
}

#[test]
fn tidy_tries_again_if_finder_does() {
    let fixture = Fixture::new("again");
    // The first look misses this one.
    let once = "if [ $n = 1 ]; then cd .claude/worktrees/again.rest-*; touch .DS_Store; fi";
    let again = fixture.half_removed("again", "rm .DS_Store", once);
    let said = fixture.tidy(&fixture.main(), &[]);
    let looks = fs::read_to_string(fixture.root.join("looks")).unwrap();
    assert_eq!(looks.lines().count(), 2, "{said}");
    assert!(!again.exists() && said.contains("removed"), "{said}");

    let fixture = Fixture::new("always");
    let write = "cd .claude/worktrees/always.rest-*; mkdir $n; touch $n/.DS_Store";
    let always = fixture.half_removed("always", "", write);
    let said = fixture.tidy(&fixture.main(), &[]);
    assert!(always.exists(), "{said}");
    assert!(said.contains("also after 5 tries"), "{said}");
}

/// Each change comes after `tidy` compared the files, and before it removes them.
#[test]
fn a_late_change_stays() {
    let changes = [
        ("late-new", "echo 1 >docs/note", "docs/note is only here"),
        // Has the same size.
        ("late-edit", "echo 2 >docs/page", "docs/page is only here"),
        (
            "late-link",
            "mv docs \"$hooks/docs\"; ln -s \"$hooks/docs\" docs",
            "docs is only here",
        ),
        (
            "late-build",
            "mv target \"$hooks/docs\"; ln -s \"$hooks/docs\" target; echo 1 >\"$hooks/docs/page\"",
            "target is only here",
        ),
        (
            "late-listed",
            "git -C ../../.. worktree add --quiet -f --detach \"$PWD/target/new\"",
            "somebody just made a new checkout there",
        ),
    ];
    each(&changes, |&(name, change, why)| {
        let fixture = Fixture::new(name);
        let late = fixture.half_removed(name, "", "");
        let change = format!("cd .claude/worktrees/{name}.rest-*; {change}");
        fs::write(fixture.root.join("late.sh"), change).unwrap();
        let said = fixture.tidy(&fixture.main(), &[]);
        assert!(said.contains(why), "{name}: {said}");
        // It has its old name again, except if git would then lose the new checkout.
        match name {
            "late-listed" => {
                let (_, aside) = said.split_once("The rest is now in ").unwrap();
                let new = Path::new(aside.lines().next().unwrap()).join("target/new");
                git(&new, &["rev-parse", "HEAD"]);
                let list = git(&fixture.main(), &["worktree", "list"]);
                assert!(list.contains(new.to_str().unwrap()), "{list}\n{said}");
            }
            "late-new" => assert!(late.join("docs/note").exists(), "{said}"),
            "late-edit" => assert_eq!(fs::read(late.join("docs/page")).unwrap(), b"2\n"),
            _ => assert!(fixture.root.join("docs/page").exists(), "{name}: {said}"),
        }
    });
}

#[test]
fn a_file_saved_to_the_old_path_stays() {
    let save = "cd .claude/worktrees; mkdir -p NAME/docs; echo 2 >NAME/docs/page";
    // The second one also has a file that must stay, but its old name is taken.
    let more = "; cd NAME.rest-*; echo 1 >note";
    each(&[("saved", ""), ("saved-more", more)], |&(name, more)| {
        let fixture = Fixture::new(name);
        let old = fixture.half_removed(name, "", "");
        let late = format!("{save}{more}").replace("NAME", name);
        fs::write(fixture.root.join("late.sh"), late).unwrap();
        let said = fixture.tidy(&fixture.main(), &[]);
        assert_eq!(fs::read(old.join("docs/page")).unwrap(), b"2\n", "{said}");
        assert_eq!(more.is_empty(), said.starts_with("removed"), "{said}");
        // Each run says once that the old path is there.
        let report = format!("worktrees/{name}: git doesn't know it");
        assert_eq!(more.is_empty(), said.contains(&report), "{said}");
        if !more.is_empty() {
            let (_, aside) = said.split_once("The rest is now in ").unwrap();
            let aside = Path::new(aside.lines().next().unwrap());
            assert!(aside.join("note").exists(), "{said}");
            // The next run still reports it.
            let said = fixture.tidy(&fixture.main(), &["--dry-run"]);
            let report = format!("{}: git doesn't know it", aside.display());
            assert!(said.contains(&report), "{said}");
        }
    });
}

#[test]
fn a_folder_that_git_doesnt_know_is_only_reported() {
    let fixture = Fixture::new("unknown");
    let known = fixture.started("known");
    let old = fixture.main().join(".claude/worktrees/old");
    fs::create_dir(&old).unwrap();
    fs::write(old.join(".DS_Store"), "").unwrap();
    for args in [&["--dry-run"][..], &[]] {
        let said = fixture.tidy(&fixture.main(), args);
        assert!(old.join(".DS_Store").exists() && known.exists(), "{said}");
        assert_eq!(said.matches("git doesn't know it").count(), 1, "{said}");
        assert!(said.contains("worktrees/old: git"), "{said}");
    }
}

/// Linux has its own list, without `lsof`.
#[cfg(target_os = "macos")]
#[test]
fn a_list_of_programs_that_was_cut_off_doesnt_count() {
    let fixture = Fixture::new("cut-off");
    let done = fixture.agent("done", Some(MERGED));
    fixture.fake("lsof", "#!/bin/sh\necho \"n$(pwd -P)\"\nkill -9 $$\n");
    let said = fixture.tidy(&fixture.main(), &[]);
    assert!(done.exists(), "{said}");
}
