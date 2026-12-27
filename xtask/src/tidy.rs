//! Removes the checkouts of agents whose work is on `main`, with their build folders.
//!
//! A checkout stays if anything in it could still matter to somebody. It says why.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::Value;

use crate::{
    Result,
    leftovers::Leftovers,
    machine,
    run::{command, output},
};

/// Where agents get their checkouts, in the main one.
const AGENTS: &str = ".claude/worktrees";

/// In bytes. A larger file counts as only here, so that nobody has to read it whole.
const LARGEST_COPY: u64 = 1024 * 1024;

/// How often to try to remove what git left. Finder may write a `.DS_Store` each time.
const TRIES: u32 = 5;

pub fn run(only_say: bool) -> Result {
    let checkouts = Checkout::all()?;
    // Git lists the main one first.
    let main = &checkouts.first().ok_or("git lists no checkout")?.path;
    let agents = main.join(AGENTS);
    // A checkout that starts from here must not look like finished work. Without the full names,
    // git may leave an old `origin/main`, depending on its settings.
    let to_ours = "+refs/heads/main:refs/remotes/origin/main";
    output("git", &["fetch", "--quiet", "origin", to_ours])?;
    if output("git", &["rev-parse", "--is-shallow-repository"])? != "false" {
        return Err(
            "git has only a part of the history, so it can't tell what is on `main`".into(),
        );
    }
    let mut stayed: Vec<&Path> = vec![];
    for checkout in checkouts.iter().filter(|c| c.path.starts_with(&agents)) {
        let name = checkout.path.display();
        let size = machine::size(&checkout.path).unwrap_or(0.0);
        let why = match checkout.reason_to_stay(main) {
            Err(why) | Ok(Some(why)) => why,
            Ok(None) if only_say => {
                println!("would go {size:>5.1} GB  {name}");
                continue;
            }
            Ok(None) => match checkout.remove(main) {
                Ok(()) => {
                    println!("removed  {size:>5.1} GB  {name}");
                    continue;
                }
                Err(why) => why,
            },
        };
        println!("stays    {size:>5.1} GB  {name}: {why}");
        stayed.push(&checkout.path);
    }
    for folder in unknown(&agents, &stayed)? {
        let size = machine::size(&folder).unwrap_or(0.0);
        let name = folder.display();
        println!("stays    {size:>5.1} GB  {name}: git doesn't know it, so look into it yourself");
    }
    Ok(())
}

/// The folders for agents that git doesn't list, such as what an earlier run left. Nothing proves
/// which commit they belong to. Leaves out what this run already said about those that `stayed`.
fn unknown(agents: &Path, stayed: &[&Path]) -> Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(agents) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        entries => entries.map_err(|e| format!("{}: {e}", agents.display()))?,
    };
    let mut folders: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    // Not the first list: since then, somebody may have made a checkout, or a folder in place of one
    // that is gone.
    let now = Checkout::all()?;
    folders.retain(|folder| {
        let listed = now.iter().map(|checkout| checkout.path.as_path());
        let mut known = listed.chain(stayed.iter().copied());
        !known.any(|path| path.starts_with(folder))
    });
    folders.sort();
    Ok(folders)
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Checkout {
    path: PathBuf,
    head: String,
    /// Empty if it's on no branch.
    branch: String,
    locked: bool,
}

impl Checkout {
    fn all() -> Result<Vec<Self>> {
        let list = output("git", &["worktree", "list", "--porcelain"])?;
        Ok(Self::parse(&list))
    }

    fn parse(list: &str) -> Vec<Self> {
        let mut all: Vec<Self> = vec![];
        for line in list.lines() {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            if key == "worktree" {
                all.push(Self {
                    path: value.into(),
                    ..Self::default()
                });
            } else if let Some(last) = all.last_mut() {
                match key {
                    "HEAD" => last.head = value.into(),
                    "branch" => last.branch = value.into(),
                    "locked" => last.locked = true,
                    _ => {}
                }
            }
        }
        all
    }

    fn reason_to_stay(&self, main: &Path) -> Result<Option<String>> {
        if let Some(why) = self.reason_here(main)? {
            return Ok(Some(why));
        }
        if let Some(why) = self.reason_on_github()? {
            return Ok(Some(why));
        }
        // GitHub takes a while, and somebody may have started to work here in the meantime.
        self.reason_here(main)
    }

    /// Only for a checkout that has no reason to stay.
    fn remove(&self, main: &Path) -> Result {
        let pointer = std::fs::read(self.path.join(".git")).map_err(|e| format!(".git: {e}"))?;
        // Without `--force`, git checks once more that nothing would get lost.
        let path = self.path.display().to_string();
        let Err(why) = output("git", &["worktree", "remove", &path]) else {
            return Ok(());
        };
        if Self::is_listed(&self.path)? {
            return Err(why);
        }
        // Git forgets a checkout even if it can't remove all of it, so no later run would know
        // what this folder is.
        self.remove_rest(main, &pointer)
            .map_err(|why| format!("git removed only a part of it, and the rest can't go: {why}"))
    }

    /// Whether git knows a checkout at this place, or in it.
    fn is_listed(place: &Path) -> Result<bool> {
        let all = Self::all()?;
        Ok(all.iter().any(|other| other.path.starts_with(place)))
    }

    fn remove_rest(&self, main: &Path, pointer: &[u8]) -> Result {
        // An error counts as still there.
        if let Ok(false) = self.path.try_exists() {
            return Ok(());
        }
        self.check_place(main, &self.path)?;
        // What a program still saves to the old path can't get lost then. If this run is stopped,
        // the next one reports the new folder.
        let mut aside = self.path.clone().into_os_string();
        aside.push(format!(".rest-{}", std::process::id()));
        let aside = PathBuf::from(aside);
        move_folder(&self.path, &aside).map_err(|e| e.to_string())?;
        self.remove_aside(main, &aside, pointer).map_err(|why| {
            // Git would lose a checkout that somebody made in there.
            let may_move = Self::is_listed(&aside) == Ok(false);
            if may_move && move_folder(&aside, &self.path).is_ok() {
                why
            } else {
                format!("{why}. The rest is now in {}", aside.display())
            }
        })
    }

    fn remove_aside(&self, main: &Path, aside: &Path, pointer: &[u8]) -> Result {
        let mut last = String::new();
        for _ in 0..TRIES {
            let leftovers = Leftovers::find(aside, &self.head, pointer)?;
            // After the look, which takes a while and doesn't see what is in the build folder.
            self.check_place(main, aside)?;
            match leftovers.remove() {
                Ok(()) => return Ok(()),
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err(format!("{last}, also after {TRIES} tries"))
    }

    /// Fails if the folder, which is at `place` now, isn't really in the one for agents, or if
    /// somebody has it.
    fn check_place(&self, main: &Path, place: &Path) -> Result {
        let real = |path: &Path| path.canonicalize().map_err(|e| e.to_string());
        let inside = place.strip_prefix(main).map_err(|e| e.to_string())?;
        let path = real(place)?;
        if !inside.starts_with(AGENTS) || path != real(main)?.join(inside) {
            return Err("a link leads to another place".into());
        }
        if Self::is_listed(&self.path)? || Self::is_listed(place)? {
            return Err("somebody just made a new checkout there".into());
        }
        if folders_in_use()?.iter().any(|f| f.starts_with(&path)) {
            return Err("a program works in it".into());
        }
        Ok(())
    }

    /// What this machine knows, as it is now.
    fn reason_here(&self, main: &Path) -> Result<Option<String>> {
        let stay = |why: &str| Ok(Some(why.to_owned()));
        if self.locked {
            return stay("it's locked");
        }
        if !Self::all()?.contains(self) {
            return stay("somebody just changed it");
        }
        if let Some(file) = self.only_here(main)? {
            return stay(&format!("{file} is only here"));
        }
        let path = self
            .path
            .canonicalize()
            .map_err(|e| format!("can't look into it: {e}"))?;
        if folders_in_use()?.iter().any(|f| f.starts_with(&path)) {
            return stay("a program works in it");
        }
        Ok(None)
    }

    /// Whether its last commit came to `main` with a PR.
    fn reason_on_github(&self) -> Result<Option<String>> {
        let stay = |why: &str| Ok(Some(why.to_owned()));
        let is_on_main = ["merge-base", "--is-ancestor", &self.head, "origin/main"];
        let answer = command("git", &is_on_main).output();
        match answer.map_err(|e| format!("git: {e}"))?.status.code() {
            Some(0) => return stay("it has no work of its own, so somebody may just have started"),
            // Only this one means no. All others are errors.
            Some(1) => {}
            _ => return stay("git can't tell if its last commit is on `main`"),
        }
        let path = format!("repos/{{owner}}/{{repo}}/commits/{}/pulls", self.head);
        let pages = output("gh", &["api", &path, "--paginate"])
            .map_err(|_| "GitHub doesn't know its last commit, or doesn't answer")?;
        // Some versions of `gh` print one list per page, others a single one.
        let pages = serde_json::Deserializer::from_str(&pages).into_iter::<Vec<Value>>();
        let pages: Vec<_> = pages
            .map(|page| page.map_err(|e| e.to_string()))
            .collect::<Result<_>>()?;
        let prs = pages.concat();
        if prs.iter().any(|pr| pr["state"] != "closed") {
            return stay("its PR is open");
        }
        // GitHub doesn't mark a PR as merged if the train merged it. But the train merges a PR of
        // its own, whose branch holds this very commit, so GitHub lists that one here.
        let is_merged = |pr: &Value| pr["merged_at"].is_string() && pr["base"]["ref"] == "main";
        if !prs.iter().any(is_merged) {
            return stay("no PR brought its last commit to `main`");
        }
        Ok(None)
    }

    /// A file that would be lost. Git removes ignored files without a question.
    fn only_here(&self, main: &Path) -> Result<Option<String>> {
        let path = self.path.display().to_string();
        let status = [
            "-C",
            &path,
            "status",
            "--porcelain",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--ignored=matching",
        ];
        let list = output("git", &status)?;
        for entry in list.split('\0').filter(|e| !e.is_empty()) {
            let (kind, file) = entry.split_at_checked(3).ok_or("git status is unclear")?;
            let is_build = file == "target/" || file.rsplit('/').next() == Some(".DS_Store");
            let may_go = kind == "!! " && (is_build || self.has_copy(file, main));
            if !may_go {
                return Ok(Some(file.to_owned()));
            }
        }
        Ok(None)
    }

    /// Whether the main checkout has this file too. A link on the way there doesn't count: it can
    /// lead back into a checkout that goes.
    fn has_copy(&self, file: &str, main: &Path) -> bool {
        let copy = main.join(file);
        let (Ok(main), Ok(real)) = (main.canonicalize(), copy.canonicalize()) else {
            return false;
        };
        real == main.join(file) && is_copy(&self.path.join(file), &copy)
    }
}

/// Gives a folder a new name, in one step. Fails if something has that name already.
fn move_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    // This takes the name. A folder can then replace it only while it's empty.
    std::fs::create_dir(to)?;
    std::fs::rename(from, to).inspect_err(|_| {
        let _ = std::fs::remove_dir(to);
    })
}

/// Whether both are small files with the same content. A link isn't one: it can lead to something
/// that never ends, or to the other file.
fn is_copy(a: &Path, b: &Path) -> bool {
    let size = |path: &Path| {
        let about = std::fs::symlink_metadata(path).ok()?;
        (about.is_file() && about.len() <= LARGEST_COPY).then_some(about.len())
    };
    let read = |path: &Path| std::fs::read(path).ok();
    size(a).is_some() && size(a) == size(b) && read(a).is_some_and(|text| read(b) == Some(text))
}

/// The folders that programs work in, for all programs that we may ask about.
fn folders_in_use() -> Result<Vec<PathBuf>> {
    let folders: Vec<PathBuf> = if cfg!(target_os = "linux") {
        let programs = std::fs::read_dir("/proc").map_err(|e| format!("/proc: {e}"))?;
        programs
            .filter_map(|program| std::fs::read_link(program.ok()?.path().join("cwd")).ok())
            .collect()
    } else {
        // It fails if it can't see one program, but still lists the others.
        let list = std::process::Command::new("lsof")
            .args(["-a", "-d", "cwd", "-F", "n"])
            .output()
            .map_err(|e| format!("lsof: {e}"))?;
        if list.status.code().is_none() {
            return Err("lsof was stopped, so its list isn't complete".into());
        }
        String::from_utf8_lossy(&list.stdout)
            .lines()
            .filter_map(|line| line.strip_prefix('n'))
            .map(PathBuf::from)
            .collect()
    };
    let this = std::env::current_dir().and_then(|folder| folder.canonicalize());
    let this = this.map_err(|e| e.to_string())?;
    // This program works in one too. If that is missing, the list can't be trusted.
    if folders.contains(&this) {
        Ok(folders)
    } else {
        Err("can't tell which folders are in use".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_gits_list() {
        let list = "worktree /a b\nHEAD 12\nbranch refs/heads/main\n\n\
            worktree /c\nHEAD 34\ndetached\nlocked agent (pid 5)\n\nworktree /d\nHEAD 5\nlocked\n";
        let checkout = |path: &str, head: &str, branch: &str, locked| Checkout {
            path: path.into(),
            head: head.into(),
            branch: branch.into(),
            locked,
        };
        let expected = [
            checkout("/a b", "12", "refs/heads/main", false),
            checkout("/c", "34", "", true),
            checkout("/d", "5", "", true),
        ];
        assert_eq!(Checkout::parse(list), expected);
    }
}
