//! What an agent on another machine reads through the hub: blocks of a registry folder of the
//! project, and what the log says.

mod support;

use kepler_protocol::hub::{Code, Question, Reply, Request};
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
        ("registry/lava/block.toml", "name = \"lava\"\n"),
        ("registry/lava/entities/heat.yaml", "kind: TagRegistry\n"),
        ("registry/lava/.DS_Store", "\0"),
        ("games/blocks/fire/block.toml", "name = \"fire\"\n"),
        ("games/fire/block.toml", "name = \"not this one\"\n"),
        ("registry/file.toml", ""),
        ("big/huge/a.md", &"\"".repeat(3 << 20)),
    ]);
    let hub = &mut project.open();
    let (mut ada, mut rev, mut pat) = (
        Agent::join(hub, "ada"),
        Agent::join(hub, "rev"),
        Agent::join(hub, "pat"),
    );
    let found = files(ada.call(hub, read_block("registry", "lava")).unwrap());
    let expected = [
        ("block.toml", "name = \"lava\"\n"),
        ("entities/heat.yaml", "kind: TagRegistry\n"),
    ];
    let expected = expected.map(|(a, b)| (a.to_owned(), b.to_owned()));
    assert_eq!(found, Some(expected.to_vec()));
    // Its folder `blocks` holds the blocks, as for `kepler block`.
    let found = files(ada.call(hub, read_block("Games", "fire")).unwrap()).unwrap();
    assert_eq!(found[0].1, "name = \"fire\"\n");
    assert_eq!(
        files(ada.call(hub, read_block("registry", "ice")).unwrap()),
        None
    );

    let mut code = |agent: &mut Agent, request| agent.call(hub, request).unwrap_err();
    let refused = code(&mut ada, read_block("nowhere", "lava"));
    assert_eq!(refused.code, Code::NotFound);
    assert!(
        refused.message.contains("hub's machine"),
        "{}",
        refused.message
    );
    assert!(!refused.message.contains("nowhere"));
    assert_eq!(
        code(&mut ada, read_block(".kepler", "local")).code,
        Code::NotAllowed
    );
    assert_eq!(
        code(&mut ada, read_block("registry#/a", "lava")).code,
        Code::BadRequest
    );
    for name in ["a/b", "..", "", "a b"] {
        let refused = code(&mut ada, read_block("registry", name));
        assert_eq!(refused.code, Code::BadRequest, "{name}");
    }
    assert_eq!(
        code(&mut ada, read_block("registry/file.toml", "lava")).code,
        Code::BadRequest
    );
    assert_eq!(
        code(&mut ada, read_block("big", "huge")).code,
        Code::BadRequest
    );
    // Only who may edit adds a block.
    for agent in [&mut rev, &mut pat] {
        let refused = code(agent, read_block("registry", "lava"));
        assert_eq!(refused.code, Code::NotAllowed);
    }
}

#[cfg(unix)]
#[test]
fn a_block_with_a_link_stays_out() {
    let project = Project::new(&[("registry/lava/block.toml", "name = \"lava\"\n")]);
    let secret = project.root.join("secret.txt");
    std::fs::write(&secret, "secret").unwrap();
    let link = project.root.join("registry/lava/KB.md");
    std::os::unix::fs::symlink(&secret, link).unwrap();
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let refused = ada.call(hub, read_block("registry", "lava")).unwrap_err();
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
