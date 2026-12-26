//! Keeps several agents on one machine from overloading it.
//!
//! - `cargo xtask room` says whether one more worker fits. The coordinator asks before each start.
//! - The gates wait for a slot, because builds are the load, not the agents that start them.
//!
//! Nothing here stops what runs already: that could lose somebody's work.

use std::{
    fs::File,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use crate::{Result, run::output, tools};

/// How many cores a gate gets. On 10 cores, one gate takes 62 s, two at once 75 s, three 90 s and
/// four 108 s: a fourth hardly gets more work done per minute.
const CORES_PER_GATE: usize = 3;
/// The most load per core. On 10 cores, one gate brings it to 11, two to 16 and three to 22.
const LOAD: f64 = 2.0;
/// The least free memory, in percent.
const MEMORY: u64 = 25;
/// The least free disk, in GB. A build folder grows to a few GB, and macOS needs some for itself.
const DISK: u64 = 40;

fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

/// What the machine says about itself.
#[derive(Clone, Copy, Debug)]
struct Machine {
    cores: usize,
    /// How many programs want a core, over the last minute.
    load: f64,
    /// In percent.
    free_memory: u64,
    /// In GB.
    free_disk: u64,
    /// 0 is normal. Only macOS says it without admin rights.
    heat: Option<u64>,
}

impl Machine {
    fn read() -> Result<Self> {
        let (load, free_memory, heat) = if cfg!(target_os = "macos") {
            let load = output("sysctl", &["-n", "vm.loadavg"])?;
            let memory = output("memory_pressure", &["-Q"])?;
            let state = "ObjC.import('Foundation'); $.NSProcessInfo.processInfo.thermalState";
            let heat = output("osascript", &["-l", "JavaScript", "-e", state])?;
            let percent = memory.rsplit(": ").next().unwrap_or_default();
            (
                number(load.trim_start_matches("{ "))?,
                number(percent)?,
                Some(number(&heat)?),
            )
        } else if cfg!(target_os = "linux") {
            let read = crate::run::read;
            (
                number(&read("/proc/loadavg")?)?,
                free_memory(&read("/proc/meminfo")?)?,
                None,
            )
        } else {
            return Err("it only knows macOS and Linux".into());
        };
        let disk = output("df", &["-Pk", "."])?;
        Ok(Self {
            cores: cores(),
            load,
            free_memory,
            free_disk: free_disk(&disk)?,
            heat,
        })
    }

    /// Why one more worker doesn't fit.
    fn problems(&self) -> Vec<String> {
        let mut problems = vec![];
        if self.load > self.cores as f64 * LOAD {
            problems.push(format!("the load is above {LOAD} per core"));
        }
        if self.free_memory < MEMORY {
            problems.push(format!("less than {MEMORY}% of the memory is free"));
        }
        if self.free_disk < DISK {
            problems.push(format!("less than {DISK} GB of the disk is free"));
        }
        if self.heat.is_some_and(|heat| heat > 0) {
            problems.push("it's hot".into());
        }
        problems
    }
}

/// The number at the start of a text.
fn number<T: std::str::FromStr>(text: &str) -> Result<T> {
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.');
    text[..end.unwrap_or(text.len())]
        .parse()
        .map_err(|_| format!("no number: {text}"))
}

fn free_memory(meminfo: &str) -> Result<u64> {
    let field = |name: &str| {
        let line = meminfo.lines().find_map(|l| l.strip_prefix(name));
        number::<u64>(line.unwrap_or_default().trim())
    };
    Ok(field("MemAvailable:")? * 100 / field("MemTotal:")?.max(1))
}

/// From `df -Pk`: the fourth column of the second line, in units of 1024 bytes.
fn free_disk(df: &str) -> Result<u64> {
    let line = df.lines().nth(1).unwrap_or_default();
    // The name of a disk can hold spaces, but the columns after it are numbers.
    let numbers: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|word| word.parse().ok())
        .collect();
    let free = numbers.get(2).ok_or("df doesn't say what is free")?;
    Ok(free * 1024 / 1_000_000_000)
}

/// Says whether one more worker fits on this machine.
pub fn room() -> Result {
    let machine = Machine::read()?;
    let heat = match machine.heat {
        None => "unknown",
        Some(0) => "normal",
        Some(_) => "hot",
    };
    println!(
        "load {:.1} on {} cores, {}% memory free, {} GB disk free, heat {heat}",
        machine.load, machine.cores, machine.free_memory, machine.free_disk
    );
    for (folder, size) in build_folders()? {
        println!("{size:>7.1} GB  {}", folder.display());
    }
    let problems = machine.problems();
    if problems.is_empty() {
        println!("room for one more worker");
        return Ok(());
    }
    Err(format!("no room: {}", problems.join(", ")))
}

/// The build folders in the checkouts of this repository, with their size in GB, largest first.
fn build_folders() -> Result<Vec<(PathBuf, f64)>> {
    let list = output("git", &["worktree", "list", "--porcelain"])?;
    let mut folders = vec![];
    for checkout in list.lines().filter_map(|l| l.strip_prefix("worktree ")) {
        let folder = Path::new(checkout).join("target");
        if folder.is_dir() {
            // It fails if a build deletes a file in the meantime, but still prints the sum.
            let out = Command::new("du").arg("-sk").arg(&folder).output();
            let out = out.map_err(|e| format!("du: {e}"))?;
            let size: f64 = number(&String::from_utf8_lossy(&out.stdout))?;
            folders.push((folder, size * 1024.0 / 1e9));
        }
    }
    folders.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(folders)
}

/// Tells the programs that a gate starts that it holds a slot. Its tests start gates too, and
/// would wait for it forever.
const HELD: &str = "KEPLER_SLOT";

/// Does heavy work once few enough gates run on this machine.
pub fn with_slot(work: impl FnOnce() -> Result) -> Result {
    if std::env::var_os(HELD).is_some() {
        return work();
    }
    // It's free again when the file closes, also if somebody kills this program.
    let _slot = slot();
    // SAFETY: nothing here has started a thread yet, so nobody reads the environment.
    unsafe { std::env::set_var(HELD, "1") };
    work()
}

fn slot() -> Option<File> {
    let slots = (cores() / CORES_PER_GATE).max(1);
    let folder = tools::cache().map(|cache| cache.join("slots"));
    match folder.and_then(|folder| wait_for_slot(&folder, slots)) {
        Ok(slot) => Some(slot),
        Err(why) => {
            // A sandbox can forbid that folder. The gates still say something without a slot.
            println!("runs without a slot: {why}");
            None
        }
    }
}

fn wait_for_slot(folder: &Path, slots: usize) -> Result<File> {
    let mut told = false;
    loop {
        if let Some(slot) = free_slot(folder, slots)? {
            return Ok(slot);
        }
        if !told {
            println!("waits for a slot: {slots} gates run on this machine");
            told = true;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn free_slot(folder: &Path, slots: usize) -> Result<Option<File>> {
    let problem = |e: std::io::Error| format!("{}: {e}", folder.display());
    std::fs::create_dir_all(folder).map_err(problem)?;
    for at in 0..slots {
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(folder.join(at.to_string()))
            .map_err(problem)?;
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(e)) => return Err(problem(e)),
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_why_there_is_no_room() {
        let calm = Machine {
            cores: 10,
            load: 20.0,
            free_memory: MEMORY,
            free_disk: DISK,
            heat: Some(0),
        };
        assert!(calm.problems().is_empty());
        assert!(Machine { heat: None, ..calm }.problems().is_empty());
        let busy = Machine {
            cores: 10,
            load: 20.1,
            free_memory: MEMORY - 1,
            free_disk: DISK - 1,
            heat: Some(1),
        };
        assert_eq!(busy.problems().len(), 4);
    }

    #[test]
    fn reads_what_the_system_prints() {
        assert_eq!(number("4.64 6.81 9.40 }"), Ok(4.64));
        assert_eq!(number::<u64>("75%"), Ok(75));
        assert!(number::<u64>("none").is_err());
        let meminfo = "MemTotal:       1000 kB\nMemFree: 1 kB\nMemAvailable:    250 kB\n";
        assert_eq!(free_memory(meminfo), Ok(25));
        let df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n";
        let disk = "/dev/disk3s5 971350180 789000000 133000000 86% /System/Volumes/Data";
        assert_eq!(free_disk(&format!("{df}{disk}")), Ok(136));
        assert_eq!(free_disk(&format!("{df}my {disk}")), Ok(136));
        assert!(free_disk(df).is_err());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn reads_this_machine() {
        let machine = Machine::read().unwrap();
        assert!(machine.free_memory <= 100, "{machine:?}");
    }

    #[test]
    fn a_slot_is_free_again_when_its_gate_ends() {
        let folder = std::env::temp_dir().join(format!("kepler-slots-{}", std::process::id()));
        let first = free_slot(&folder, 2).unwrap();
        let second = free_slot(&folder, 2).unwrap();
        assert!(first.is_some() && second.is_some());
        assert!(free_slot(&folder, 2).unwrap().is_none());
        drop(first);
        // A program that another test starts right now holds a copy until it runs.
        let freed = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            free_slot(&folder, 2).unwrap().is_some()
        });
        assert!(freed);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
