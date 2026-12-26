//! Removes the checkouts of agents whose work is on `main`, with their build folders.
//!
//! A checkout stays if anything in it could still matter to somebody. It says why.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{
    Result, machine,
    run::{command, output},
};

/// Where agents get their checkouts, in the main one.
const AGENTS: &str = ".claude/worktrees";

/// In bytes. A larger file counts as only here, so that nobody has to read it whole.
const LARGEST_COPY: u64 = 1024 * 1024;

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
    for checkout in checkouts.iter().filter(|c| c.path.starts_with(&agents)) {
        let name = checkout.path.display();
        let size = machine::size(&checkout.path).unwrap_or(0.0);
        match checkout.reason_to_stay(main) {
            Err(why) | Ok(Some(why)) => println!("stays    {size:>5.1} GB  {name}: {why}"),
            Ok(None) if only_say => println!("would go {size:>5.1} GB  {name}"),
            Ok(None) => {
                // Without `--force`, git checks once more that nothing would get lost.
                match output("git", &["worktree", "remove", &name.to_string()]) {
                    Ok(_) => println!("removed  {size:>5.1} GB  {name}"),
                    Err(why) => println!("stays    {size:>5.1} GB  {name}: {why}"),
                }
            }
        }
    }
    Ok(())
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
