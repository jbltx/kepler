//! Replays on disk.

use crate::Result;
use kepler_replay::is_replay;
use std::{
    fs::{self, File},
    io::{ErrorKind, Read},
    path::Path,
};

/// Where a replay goes if nobody says so.
pub const DEFAULT: &str = "arena.replay";

/// Writes a replay. An older one goes, but any other file stays.
pub fn save(path: &Path, replay: &[u8]) -> Result {
    may_replace(path)?;
    fs::write(path, replay).map_err(|e| format!("can't write {}: {e}", path.display()))?;
    println!("wrote {}", path.display());
    Ok(())
}

/// Writes the hashes that a client restored from a server. An older such file goes, but any other
/// file stays.
pub fn save_restored(path: &Path, ticks: &[(u64, u64)]) -> Result {
    may_replace_restored(path)?;
    let text = crate::hashes::restored(ticks);
    fs::write(path, text).map_err(|e| format!("can't write {}: {e}", path.display()))?;
    println!("wrote {} hashes to {}", ticks.len(), path.display());
    Ok(())
}

/// Whether a file of restored hashes may go there, as [`may_replace`] for a replay.
pub fn may_replace_restored(path: &Path) -> Result {
    if path.is_dir() {
        return Err(format!("{}: this is a folder", path.display()).into());
    }
    let other = fs::read(path)
        .ok()
        .is_some_and(|old| !old.is_empty() && !old.starts_with(crate::hashes::RESTORED.as_bytes()));
    if other {
        let path = path.display();
        return Err(format!("{path}: this file exists and has no hashes, so it is kept").into());
    }
    Ok(())
}

/// Whether two paths are of the same file, also if it isn't there yet.
pub fn is_same(a: &Path, b: &Path) -> bool {
    let place = |path: &Path| {
        let folder = path.parent().filter(|folder| *folder != Path::new(""));
        let folder = folder.unwrap_or(Path::new(".")).canonicalize();
        let there = path.canonicalize().ok();
        there.or_else(|| Some(folder.ok()?.join(path.file_name()?)))
    };
    a == b || place(a).is_some_and(|a| Some(a) == place(b))
}

/// Worth asking before a long run, and not only after it.
pub fn may_replace(path: &Path) -> Result {
    let failed = |e| format!("{}: {e}", path.display());
    let kind = match fs::metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        kind => kind.map_err(failed)?,
    };
    if kind.is_dir() {
        return Err(format!("{}: this is a folder", path.display()).into());
    }
    // A device or a pipe has nothing to lose, and reading it could wait forever.
    if !kind.is_file() {
        return Ok(());
    }
    let mut start = vec![];
    let file = File::open(path).map_err(failed)?;
    file.take(16).read_to_end(&mut start).map_err(failed)?;
    if start.is_empty() || is_replay(&start) {
        return Ok(());
    }
    let path = path.display();
    Err(format!("{path}: this file exists and isn't a replay, so it is kept").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hashes;

    #[test]
    fn a_file_has_many_paths() {
        let here = |path: &str| Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
        // One that is there, and one that isn't.
        for file in ["Cargo.toml", "new.png"] {
            assert!(is_same(&here(file), &here(&format!("src/../{file}"))));
            assert!(is_same(Path::new(file), Path::new(&format!("./{file}"))));
            assert!(!is_same(&here(file), &here(&format!("src/{file}"))));
            assert!(!is_same(&here(file), &here("other.png")));
        }
        let nowhere = Path::new("no/such/a.png");
        assert!(is_same(nowhere, nowhere) && !is_same(nowhere, Path::new("no/such/b.png")));
    }

    #[test]
    fn only_a_replay_goes() {
        let folder = std::env::temp_dir().join(format!("kepler-player-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("a.replay");
        let (long, short) = (hashes::replay(9).unwrap(), hashes::replay(3).unwrap());
        for replay in [&long, &short] {
            save(&path, replay).unwrap();
            assert_eq!(&fs::read(&path).unwrap(), replay);
        }
        fs::write(&path, "my notes").unwrap();
        let why = save(&path, &long).unwrap_err().to_string();
        assert!(why.ends_with("isn't a replay, so it is kept"), "{why}");
        assert_eq!(fs::read(&path).unwrap(), b"my notes");
        let why = save(&folder, &long).unwrap_err().to_string();
        assert!(why.ends_with("this is a folder"), "{why}");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn only_restored_hashes_go() {
        let folder = std::env::temp_dir().join(format!("kepler-hashes-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("a.hashes");
        save_restored(&path, &[(1, 2), (3, 4)]).unwrap();
        save_restored(&path, &[(5, 6)]).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text, hashes::restored(&[(5, 6)]));
        fs::write(&path, "my notes").unwrap();
        let why = save_restored(&path, &[]).unwrap_err().to_string();
        assert!(why.ends_with("has no hashes, so it is kept"), "{why}");
        assert_eq!(fs::read(&path).unwrap(), b"my notes");
        let why = save_restored(&folder, &[]).unwrap_err().to_string();
        assert!(why.ends_with("this is a folder"), "{why}");
        fs::remove_dir_all(&folder).unwrap();
    }
}
