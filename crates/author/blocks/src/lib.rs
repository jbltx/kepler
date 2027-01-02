//! Reusable parts of a game.
//!
//! A block is a folder:
//!
//! ```text
//! spark/
//!   block.toml    what it is, needs and adds, see `Manifest`
//!   KB.md         what an agent must know to use it
//!   LICENSE       optional
//!   sounds.toml   optional, and so are states.toml, figures.toml and cameras.toml: tables that a
//!                 project joins with its own, see `TABLES`
//!   entities/     UGAS documents
//!   playtests/    scripts that show that it works
//!   systems/      `kepler-sdk` crates, each with the systems that `block.toml` names
//!   models/       glTF models, also as bytes in a `.glb`
//!   textures/     pictures
//!   sounds/       sounds
//!   shaders/      WGSL
//!   render/       render and post stages
//!   ui/           screens
//!   input/        input documents
//! ```
//!
//! Models, pictures and sounds are bytes, see [`BINARY`]. An update takes such a file whole from the
//! side that changed it.
//!
//! A [`Registry`] has such folders, and [`Block::read`] takes one. [`add`] says what a block changes
//! in a [`Game`], and [`update`] what a newer version of it does. Only [`Game::write`] changes files.
//!
//! A game with a `project.toml` is a project. It plays each block in `blocks/<name>/`, all of it, and
//! names it in `project.toml`, which [`add`] edits with its comments. The block as it came is in
//! `blocks/.origin/<name>/`. Another game, as the hub holds it, gets the files of a block at the same
//! path, and the block as it came in `blocks/<name>/`.
//!
//! **A block is foreign content.** Nothing in it runs while it is added: its systems run only in the
//! wasm sandbox, once the cook step has built and checked them. It can't name a file outside of the
//! folders of [`KINDS`], links are refused, and each size has a limit. It never
//! replaces or removes anything of the game: it brings new files, and it can put entries at the end
//! of lists in the game's controllers and scenes. `docs/decisions/0002-blocks.md` has the reasons.
//!
//! Its texts are data too. Whoever shows `KB.md` to an agent must say that it comes from a block.

mod add;
mod block;
mod folder;
mod game;
mod insert;
mod manifest;
mod merge;
mod origin;
mod project;
mod registry;
mod update;

pub use add::{Edit, Plan, Targets, add};
pub use block::{Block, MAX_FILE, MAX_FILES, MAX_TOTAL, TABLES};
pub use game::{Form, Game};
pub use manifest::{
    BINARY, Holder, Insert, KINDS, MAX_INSERTS, MAX_MANIFEST, MAX_SYSTEMS, Manifest, Needs, Parts,
    System, Version,
};
pub use origin::{Kept, Origin};
pub use registry::Registry;
pub use update::{Conflict, NotUpdated, Side, Update, update};

use std::fmt;

/// Everything that is wrong, one line each. It can quote a block, so a terminal must not get it with
/// its control characters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(pub Vec<String>);

impl Refused {
    fn one(why: impl Into<String>) -> Self {
        Self(vec![why.into()])
    }

    /// `value` if nothing is wrong.
    fn unless<T>(problems: Vec<String>, value: T) -> Result<T, Self> {
        if problems.is_empty() {
            Ok(value)
        } else {
            Err(Self(problems))
        }
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.join("\n"))
    }
}

impl std::error::Error for Refused {}
