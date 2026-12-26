//! Removes the checkouts of agents whose work is on `main`, with their build folders.
//!
//! A checkout stays if anything in it could still matter to somebody. It says why.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{Result, machine, run::output};

/// Where agents get their checkouts, in the main one.
const AGENTS: &str = ".claude/worktrees";

pub fn run(only_say: bool) -> Result {
    let list = output("git", &["worktree", "list", "--porcelain"])?;
    let checkouts = Checkout::parse(&list);
    // Git lists the main one first.
    let main = &checkouts.first().ok_or("git lists no checkout")?.path;
    let agents = main.join(AGENTS);
    let used = folders_in_use()?;
    // A checkout that starts from here must not look like finished work.
    output("git", &["fetch", "--quiet", "origin", "main"])?;
    for checkout in checkouts.iter().filter(|c| c.path.starts_with(&agents)) {
        let name = checkout.path.display();
        let size = machine::size(&checkout.path).unwrap_or(0.0);
        match checkout.reason_to_stay(main, &used) {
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
    locked: bool,
}

impl Checkout {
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
                    "locked" => last.locked = true,
                    _ => {}
                }
            }
        }
        all
    }

    /// The cheap questions come first, GitHub last.
    fn reason_to_stay(&self, main: &Path, used: &[PathBuf]) -> Result<Option<String>> {
        let stay = |why: &str| Ok(Some(why.to_owned()));
        if self.locked {
            return stay("it's locked");
        }
        let path = self
            .path
            .canonicalize()
            .map_err(|e| format!("can't look into it: {e}"))?;
        if used.iter().any(|folder| folder.starts_with(&path)) {
            return stay("a program works in it");
        }
        if let Some(file) = self.only_here(main)? {
            return stay(&format!("{file} is only here"));
        }
        let is_on_main = ["merge-base", "--is-ancestor", &self.head, "origin/main"];
        if output("git", &is_on_main).is_ok() {
            return stay("it has no work of its own, so somebody may just have started");
        }
        let path = format!("repos/{{owner}}/{{repo}}/commits/{}/pulls", self.head);
        let prs = output("gh", &["api", &path])
            .map_err(|_| "GitHub doesn't know its last commit, or doesn't answer")?;
        let prs: Value = serde_json::from_str(&prs).map_err(|e| e.to_string())?;
        let prs = prs.as_array().map_or(&[][..], Vec::as_slice);
        if prs.iter().any(|pr| pr["state"] != "closed") {
            return stay("its PR is open");
        }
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
            let read = |folder: &Path| std::fs::read(folder.join(file)).ok();
            let mine = read(&self.path);
            let is_copy = mine.is_some() && mine == read(main);
            if kind != "!! " || !(is_build || is_copy) {
                return Ok(Some(file.to_owned()));
            }
        }
        Ok(None)
    }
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
        let checkout = |path: &str, head: &str, locked| Checkout {
            path: path.into(),
            head: head.into(),
            locked,
        };
        let expected = [
            checkout("/a b", "12", false),
            checkout("/c", "34", true),
            checkout("/d", "5", true),
        ];
        assert_eq!(Checkout::parse(list), expected);
    }
}
