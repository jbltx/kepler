//! What an agent on another machine reads through the hub: blocks of a registry folder of the
//! project, and what the log says.

mod support;

use std::{io, path::PathBuf};

use kepler_hub::{Disk, Folder, Hub, Kind};
use kepler_protocol::hub::{Call, Code, FromHub, Question, Reply, Request};
use serde_json::json;
use support::{Agent, Project, path, text};

fn read_block(registry: &str, name: &str) -> Request {
    Request::ReadBlock {
        registry: path(registry),
        name: name.into(),
    }
}

fn files(reply: Reply) -> Option<Vec<(String, String)>> {
    match reply {
        Reply::Block { files } => files.map(|files| files.into_iter().collect()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_block_comes_from_a_folder_of_the_project() {
    let project = Project::new(&[
        ("registry/acid/block.toml", "name = \"acid\"\n"),
        ("registry/acid/entities/heat.yaml", "kind: TagRegistry\n"),
        ("registry/acid/.DS_Store", "\0"),
        ("other/blocks/fire/block.toml", "name = \"fire\"\n"),
        ("other/fire/block.toml", "name = \"not this one\"\n"),
        ("registry/file.toml", ""),
        ("big/huge/a.md", &"\"".repeat(3 << 20)),
    ]);
    let hub = &mut project.open();
    let (mut ada, mut rev, mut pat) = (
        Agent::join(hub, "ada"),
        Agent::join(hub, "rev"),
        Agent::join(hub, "pat"),
    );
    let found = files(ada.call(hub, read_block("registry", "acid")).unwrap());
    let expected = [
        ("block.toml", "name = \"acid\"\n"),
        ("entities/heat.yaml", "kind: TagRegistry\n"),
    ];
    let expected = expected.map(|(a, b)| (a.to_owned(), b.to_owned()));
    assert_eq!(found, Some(expected.to_vec()));
    // Its folder `blocks` holds the blocks, as for `kepler block`.
    let found = files(ada.call(hub, read_block("Other", "fire")).unwrap()).unwrap();
    assert_eq!(found[0].1, "name = \"fire\"\n");
    assert_eq!(
        files(ada.call(hub, read_block("registry", "ice")).unwrap()),
        None
    );

    // The wire format refuses these, and so does a hub that gets them from its own program.
    let direct = |hub: &mut Hub, agent: &Agent, registry: &str| {
        let call = Call {
            id: 1,
            session: Some(agent.session.id.clone()),
            request: read_block(registry, "acid"),
        };
        assert!(serde_json::from_value::<Call>(serde_json::to_value(&call).unwrap()).is_err());
        match hub.call(call) {
            FromHub::Reply { result, .. } => result.unwrap_err().code,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(direct(hub, &ada, ".kepler"), Code::NotAllowed);
    assert_eq!(direct(hub, &ada, ".Kepler/registry"), Code::NotAllowed);
    assert_eq!(direct(hub, &ada, "registry#/a"), Code::BadRequest);

    let mut code = |agent: &mut Agent, request| agent.call(hub, request).unwrap_err();
    let refused = code(&mut ada, read_block("nowhere", "acid"));
    assert_eq!(refused.code, Code::NotFound);
    assert!(
        refused.message.contains("hub's machine"),
        "{}",
        refused.message
    );
    assert!(!refused.message.contains("nowhere"));
    for name in ["a/b", "..", "", "a b"] {
        let refused = code(&mut ada, read_block("registry", name));
        assert_eq!(refused.code, Code::BadRequest, "{name}");
    }
    assert_eq!(
        code(&mut ada, read_block("registry/file.toml", "acid")).code,
        Code::BadRequest
    );
    assert_eq!(
        code(&mut ada, read_block("big", "huge")).code,
        Code::BadRequest
    );
    // Only who may edit adds a block.
    for agent in [&mut rev, &mut pat] {
        let refused = code(agent, read_block("registry", "acid"));
        assert_eq!(refused.code, Code::NotAllowed);
    }
}

#[cfg(unix)]
#[test]
fn a_block_with_a_link_stays_out() {
    let project = Project::new(&[("registry/acid/block.toml", "name = \"acid\"\n")]);
    let secret = project.root.join("secret.txt");
    std::fs::write(&secret, "secret").unwrap();
    let link = project.root.join("registry/acid/KB.md");
    std::os::unix::fs::symlink(&secret, link).unwrap();
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let refused = ada.call(hub, read_block("registry", "acid")).unwrap_err();
    assert_eq!(refused.code, Code::BadRequest);
    assert!(!refused.message.contains("secret"));
}

#[test]
fn a_look_needs_a_program_that_answers_it() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let (mut ada, mut rev, mut pat) = (
        Agent::join(hub, "ada"),
        Agent::join(hub, "rev"),
        Agent::join(hub, "pat"),
    );
    let retro = || Request::Look {
        question: Question::Retro {},
    };
    let refused = ada.call(hub, retro()).unwrap_err();
    assert_eq!(refused.code, Code::Unsupported);

    hub.answer_looks(Box::new(|question| match question {
        Question::Retro {} => Ok(json!({ "conflicts": [] })),
        Question::Audit { what } => Ok(json!("x".repeat(what.as_str().len() << 21))),
    }));
    let looked = rev.call(hub, retro()).unwrap();
    assert_eq!(
        looked,
        Reply::Looked {
            answer: json!({ "conflicts": [] })
        }
    );
    let large = Request::Look {
        question: Question::Audit { what: text("r12") },
    };
    assert_eq!(ada.code(hub, large), Code::BadRequest);
    assert_eq!(pat.code(hub, retro()), Code::NotAllowed);
}

/// Removes a file just before the hub reads it, as somebody else can while the hub reads a block.
struct Vanishing {
    folder: Folder,
    root: PathBuf,
    file: &'static str,
}

impl Disk for Vanishing {
    fn entries(&self, folder: &str) -> io::Result<Vec<(String, Kind)>> {
        self.folder.entries(folder)
    }
    fn read(&self, file: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
        if file == self.file {
            std::fs::remove_file(self.root.join(file))?;
        }
        self.folder.read(file, limit)
    }
    fn read_at(&self, file: &str, from: u64, into: &mut [u8]) -> io::Result<usize> {
        self.folder.read_at(file, from, into)
    }
    fn make_folder(&mut self, folder: &str) -> io::Result<()> {
        self.folder.make_folder(folder)
    }
    fn append(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
        self.folder.append(file, bytes)
    }
    fn cut(&mut self, file: &str, length: u64) -> io::Result<()> {
        self.folder.cut(file, length)
    }
    fn put(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
        self.folder.put(file, bytes)
    }
    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.folder.rename(from, to)
    }
    fn remove(&mut self, file: &str) -> io::Result<()> {
        self.folder.remove(file)
    }
    fn sync_file(&mut self, file: &str) -> io::Result<()> {
        self.folder.sync_file(file)
    }
    fn sync_folder(&mut self, folder: &str) -> io::Result<()> {
        self.folder.sync_folder(folder)
    }
}

/// An empty file in its place would look like a block that has one.
#[test]
fn a_file_that_goes_away_while_the_hub_reads_refuses_the_read() {
    let project = Project::new(&[
        ("registry/acid/block.toml", "name = \"acid\"\n"),
        ("registry/acid/heat.yaml", "kind: TagRegistry\n"),
    ]);
    let disk = Vanishing {
        folder: project.folder(),
        root: project.root.clone(),
        file: "registry/acid/heat.yaml",
    };
    let hub = &mut project.try_open(disk).unwrap();
    let mut ada = Agent::join(hub, "ada");
    let refused = ada.call(hub, read_block("registry", "acid")).unwrap_err();
    assert_eq!(refused.code, Code::NotFound);
    assert!(refused.message.contains("again"), "{}", refused.message);
    // The read that comes next sees the block as it is now.
    let found = files(ada.call(hub, read_block("registry", "acid")).unwrap()).unwrap();
    assert_eq!(
        found,
        [("block.toml".to_owned(), "name = \"acid\"\n".to_owned())]
    );
}
