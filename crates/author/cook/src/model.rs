//! Models by content hash.

use crate::{Hash, Store};
use std::{fmt, io, path::PathBuf};

/// A model in the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookedModel {
    pub hash: Hash,
    pub path: PathBuf,
    /// Whether the store had it already, so that nothing was checked or written.
    pub was_there: bool,
}

/// Why a model wasn't cooked.
#[derive(Debug)]
pub enum ModelError {
    /// The store can't be read or written.
    Io(io::Error),
    /// The engine can't read it. The text says why.
    Model(kepler_anim::Error),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Model(e) => write!(f, "not a model the engine reads: {e}"),
        }
    }
}

impl std::error::Error for ModelError {}

/// Checks a GLB file with the engine's own loader and stores it under the SHA-256 of its bytes.
/// Bytes that the store has already are not checked again: they passed when they went in.
///
/// # Errors
/// If the engine can't read the model, or the store can't be read or written.
pub fn cook_model(bytes: &[u8], store: &Store) -> Result<CookedModel, ModelError> {
    let hash = Hash::of(bytes);
    if store.get(hash).map_err(ModelError::Io)?.is_some() {
        return Ok(CookedModel {
            hash,
            path: store.path(hash),
            was_there: true,
        });
    }
    kepler_anim::Model::from_glb(bytes).map_err(ModelError::Model)?;
    let (hash, path) = store.put(bytes).map_err(ModelError::Io)?;
    Ok(CookedModel {
        hash,
        path,
        was_there: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_anim::TEST_FIGURE;
    use std::fs;

    fn store(name: &str) -> Store {
        let root =
            std::env::temp_dir().join(format!("kepler-cook-model-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        Store::models(root)
    }

    #[test]
    fn a_model_is_stored_once_by_its_hash() {
        let store = store("once");
        let first = cook_model(TEST_FIGURE, &store).unwrap();
        assert_eq!(first.hash, Hash::of(TEST_FIGURE));
        assert_eq!(first.path, store.root().join(format!("{}.glb", first.hash)));
        assert!(!first.was_there);
        assert_eq!(fs::read(&first.path).unwrap(), TEST_FIGURE);
        let again = cook_model(TEST_FIGURE, &store).unwrap();
        assert_eq!((again.hash, again.was_there), (first.hash, true));
        let _ = fs::remove_dir_all(store.root());
    }

    #[test]
    fn a_broken_model_is_refused_and_not_stored() {
        let store = store("broken");
        let cut = &TEST_FIGURE[..TEST_FIGURE.len() / 2];
        let error = cook_model(cut, &store).unwrap_err();
        assert_eq!(
            error.to_string(),
            "not a model the engine reads: a chunk of the GLB is cut off"
        );
        assert_eq!(store.get(Hash::of(cut)).unwrap(), None);
        let _ = fs::remove_dir_all(store.root());
    }

    /// A damaged file in the store isn't taken for the model: it is checked and written again.
    #[test]
    fn a_damaged_file_in_the_store_is_cooked_again() {
        let store = store("damaged");
        let path = cook_model(TEST_FIGURE, &store).unwrap().path;
        fs::write(&path, b"damaged").unwrap();
        let again = cook_model(TEST_FIGURE, &store).unwrap();
        assert!(!again.was_there);
        assert_eq!(fs::read(&path).unwrap(), TEST_FIGURE);
        let _ = fs::remove_dir_all(store.root());
    }
}
