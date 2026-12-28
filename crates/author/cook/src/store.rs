//! Cooked scripts and models by content hash.

use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
    process, thread,
};

use sha2::{Digest, Sha256};

/// The SHA-256 of a cooked script or model. Its text is lowercase hex.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hash(pub [u8; 32]);

impl Hash {
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }
}

impl fmt::Display for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

/// A folder of cooked files, one file `<hash>.wasm` or `<hash>.glb` each. Sessions can share one: a
/// file is complete once it has its name, and the same hash always means the same bytes.
#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
    extension: &'static str,
}

impl Store {
    /// For scripts.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            extension: "wasm",
        }
    }

    /// For models, see [`cook_model`](crate::cook_model). It can share a folder with scripts.
    pub fn models(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            extension: "glb",
        }
    }

    pub fn path(&self, hash: Hash) -> PathBuf {
        self.root.join(format!("{hash}.{}", self.extension))
    }

    /// Stores `bytes` and returns their hash and file. Bytes that are there already stay.
    ///
    /// # Errors
    /// If the folder can't be written.
    pub fn put(&self, bytes: &[u8]) -> io::Result<(Hash, PathBuf)> {
        let hash = Hash::of(bytes);
        let path = self.path(hash);
        if self.get(hash)?.is_none() {
            fs::create_dir_all(&self.root)?;
            // Another process or thread can write the same file at the same time, so each writes
            // its own part. A thread runs one `put` at a time.
            let part = self.root.join(format!(
                "{hash}.{}.{:?}.part",
                process::id(),
                thread::current().id()
            ));
            fs::write(&part, bytes)?;
            fs::rename(&part, &path)?;
        }
        Ok((hash, path))
    }

    /// The bytes with this hash, if the store has them. A file that doesn't match its name counts
    /// as missing, and the next [`Store::put`] replaces it.
    ///
    /// # Errors
    /// If the file is there but can't be read.
    pub fn get(&self, hash: Hash) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.path(hash)) {
            Ok(bytes) if Hash::of(&bytes) == hash => Ok(Some(bytes)),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> Store {
        let root = std::env::temp_dir().join(format!("kepler-cook-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&root);
        Store::new(root)
    }

    #[test]
    fn hash_is_sha256() {
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(Hash::of(b"").to_string(), empty);
    }

    #[test]
    fn keeps_bytes_by_hash() {
        let store = store("keeps");
        let (hash, path) = store.put(b"script").unwrap();
        assert_eq!(path, store.root().join(format!("{hash}.wasm")));
        assert_eq!(store.put(b"script").unwrap(), (hash, path));
        assert_eq!(store.get(hash).unwrap().as_deref(), Some(&b"script"[..]));
        assert_eq!(store.get(Hash::of(b"other")).unwrap(), None);
        let _ = fs::remove_dir_all(store.root());
    }

    #[test]
    fn threads_put_the_same_bytes() {
        let store = store("threads");
        // Large, so that one thread still writes when another renames.
        let bytes = vec![7; 1 << 20];
        for _ in 0..20 {
            let _ = fs::remove_dir_all(store.root());
            let start = std::sync::Barrier::new(8);
            thread::scope(|scope| {
                let puts: Vec<_> = (0..8)
                    .map(|_| {
                        scope.spawn(|| {
                            start.wait();
                            store.put(&bytes)
                        })
                    })
                    .collect();
                for put in puts {
                    put.join().unwrap().unwrap();
                }
            });
            assert_eq!(store.get(Hash::of(&bytes)).unwrap(), Some(bytes.clone()));
        }
        let _ = fs::remove_dir_all(store.root());
    }

    #[test]
    fn models_have_their_own_name() {
        let root = store("models").root().to_path_buf();
        let (hash, path) = Store::models(&root).put(b"model").unwrap();
        assert_eq!(path, root.join(format!("{hash}.glb")));
        assert_eq!(Store::new(&root).get(hash).unwrap(), None);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn replaces_a_damaged_file() {
        let store = store("damaged");
        let (hash, path) = store.put(b"script").unwrap();
        fs::write(&path, b"scrypt").unwrap();
        assert_eq!(store.get(hash).unwrap(), None);
        store.put(b"script").unwrap();
        assert_eq!(store.get(hash).unwrap().as_deref(), Some(&b"script"[..]));
        let _ = fs::remove_dir_all(store.root());
    }
}
