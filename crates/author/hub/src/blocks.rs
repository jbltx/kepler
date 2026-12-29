//! Reads a block from a registry folder of the project, for an agent whose tools run on another
//! machine. The agent plans the change itself, as for a registry on its own machine, and sends it
//! as one edit.
//!
//! The rules are those of `kepler-blocks`: the blocks are in the registry's folder `blocks` if it
//! has one, and each block is a folder with its name. The hub only reads files and folders: no
//! link, nothing in `.kepler`, and nothing outside the project.

use std::collections::BTreeMap;

use kepler_protocol::{
    Path,
    hub::{Code, Refusal, Reply},
};

use crate::{
    Hub, data,
    disk::{Blocked, Kind, locate_folder},
    files::disk,
    refuse,
    state::is_private,
};

/// The most files and folders in one block, as `kepler-blocks` allows.
const MOST: usize = 1024;
/// Finder on a Mac puts it everywhere.
const FINDER: &str = ".DS_Store";

impl Hub {
    /// Answers a [`Request::ReadBlock`](kepler_protocol::hub::Request::ReadBlock).
    pub(crate) fn read_block(&self, registry: &Path, name: &str) -> Result<Reply, Refusal> {
        if !registry.pointer().is_empty() {
            return refuse(
                Code::BadRequest,
                "a registry is a folder. Leave out the `#`",
            );
        }
        if is_private(registry.doc()) {
            return refuse(Code::NotAllowed, "`.kepler` belongs to the hub");
        }
        let (root, exists) = self.folder(registry.doc())?;
        if !exists {
            return refuse(
                Code::NotFound,
                "the project has no such folder, on the hub's machine",
            );
        }
        let (blocks, has_blocks) = self.folder(&format!("{root}/blocks"))?;
        let base = if has_blocks { blocks } else { root };
        let is_name = !name.contains('/') && Path::parse(&format!("{base}/{name}")).is_ok();
        if !is_name {
            return refuse(
                Code::BadRequest,
                "the name of a block is one folder name, with only ASCII letters, digits, `_`, `-` \
                 and `.`",
            );
        }
        let (folder, exists) = self.folder(&format!("{base}/{name}"))?;
        if !exists {
            return Ok(Reply::Block { files: None });
        }
        let files = self.block_files(&folder)?;
        // Quotes and line ends take more room in JSON.
        if serde_json::to_vec(&files).map_or(true, |json| json.len() > data::MAX_BYTES) {
            return refuse(Code::BadRequest, too_large());
        }
        Ok(Reply::Block { files: Some(files) })
    }

    /// How the disk spells a folder, and whether it is there.
    fn folder(&self, folder: &str) -> Result<(String, bool), Refusal> {
        match locate_folder(&*self.disk, folder) {
            Ok(found) => Ok(found),
            Err(Blocked::Disk(e)) => disk(Err(e)),
            Err(Blocked::File(why)) => refuse(Code::BadRequest, format!("in the registry: {why}")),
        }
    }

    /// Each file below `folder`, by its path inside it.
    fn block_files(&self, folder: &str) -> Result<BTreeMap<String, String>, Refusal> {
        let mut files = BTreeMap::new();
        let (mut total, mut count) = (0, 0);
        // Not a recursive function, so that the depth of the folders doesn't matter.
        let mut folders = vec![String::new()];
        while let Some(inside) = folders.pop() {
            let at = |name: &str| match inside.as_str() {
                "" => name.to_owned(),
                inside => format!("{inside}/{name}"),
            };
            let place = match inside.as_str() {
                "" => folder.to_owned(),
                inside => format!("{folder}/{inside}"),
            };
            for (name, kind) in disk(self.disk.entries(&place))? {
                if name == FINDER {
                    continue;
                }
                count += 1;
                if count > MOST {
                    let why = format!("a block has at most {MOST} files and folders");
                    return refuse(Code::BadRequest, why);
                }
                match kind {
                    Kind::Folder => folders.push(at(&name)),
                    Kind::File => {
                        let read = disk(
                            self.disk
                                .read(&format!("{place}/{name}"), data::MAX_BYTES + 1),
                        )?;
                        // Somebody removed it since the hub listed the folder. Without it, the
                        // agent would add a block that has an empty file.
                        let Some(bytes) = read else {
                            return refuse(
                                Code::NotFound,
                                "a file of the block went away while the hub read it. Read the \
                                 block again",
                            );
                        };
                        total += bytes.len();
                        if total > data::MAX_BYTES {
                            return refuse(Code::BadRequest, too_large());
                        }
                        let Ok(text) = String::from_utf8(bytes) else {
                            return refuse(
                                Code::BadRequest,
                                "a file of the block isn't UTF-8 text",
                            );
                        };
                        files.insert(at(&name), text);
                    }
                    Kind::Other | Kind::BadName => {
                        return refuse(
                            Code::BadRequest,
                            "the block has a link, a device or a name that isn't Unicode. The hub \
                             only reads files and folders",
                        );
                    }
                }
            }
        }
        Ok(files)
    }
}

fn too_large() -> String {
    format!(
        "a block has at most {} MiB in all through the hub",
        data::MAX_BYTES >> 20
    )
}
