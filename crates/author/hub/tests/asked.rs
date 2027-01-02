//! An agent asks the project's owner for a block. The hub keeps the request and changes no file of
//! the project: the owner adds the block with `kepler block add`, or refuses it.

mod support;

use kepler_hub::{Config, Hub, Member, asked_blocks, is_block_name, refuse_block};
use kepler_protocol::{
    TaskId,
    hub::{Code, Event, Reply, Request, Role, Task, TaskState},
};
use support::{Agent, Project, agent, pattern, text};

const PROJECT: &str = "name = \"moors\"\n";

fn ask(name: &str, why: &str) -> Request {
    Request::AskBlock {
        name: name.into(),
        why: text(why),
    }
}

fn asked(agent: &mut Agent, hub: &mut Hub, name: &str, why: &str) -> Task {
    match agent.call(hub, ask(name, why)) {
        Ok(Reply::BlockAsked { task }) => task,
        other => panic!("{other:?}"),
    }
}

fn update(task: &TaskId, state: TaskState) -> Request {
    Request::UpdateTask {
        task: task.clone(),
        state,
    }
}

fn heard_state(agent: &Agent, wanted: &TaskId) -> Option<TaskState> {
    agent.heard().into_iter().find_map(|event| match event {
        Event::TaskUpdated { task, state } if task == wanted => Some(state.clone()),
        _ => None,
    })
}

#[test]
fn an_agent_asks_the_owner_adds_and_the_agent_sees_it() {
    let project = Project::new(&[("project.toml", PROJECT)]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));

    let task = asked(&mut ada, hub, "mist", "the moor needs fog");
    assert_eq!(task.block.as_deref(), Some("mist"));
    assert_eq!(task.by, agent("ada"));
    assert_eq!(task.title.untrusted_text, "the moor needs fog");
    assert_eq!(task.state, TaskState::Open);
    // No file of the project changes, only the hub's own.
    assert_eq!(project.text("project.toml").unwrap(), PROJECT);
    assert!(project.files("blocks").is_empty());
    assert!(
        project
            .json(&format!(".kepler/tasks/{}.json", task.id))
            .is_some()
    );

    // Asking again, also as another agent, gives the open request.
    assert_eq!(asked(&mut ada, hub, "mist", "again"), task);
    assert_eq!(asked(&mut bob, hub, "mist", "me too"), task);
    assert!(ada.brief(hub).tasks.contains(&task));
    let open = asked_blocks(&project.root).unwrap();
    assert_eq!(open, vec![task.clone()]);

    // Only the hub sets it done.
    let refused = ada
        .call(hub, update(&task.id, TaskState::Done))
        .unwrap_err();
    assert_eq!(refused.code, Code::NotAllowed);
    assert!(
        refused.message.contains("once the project has it"),
        "{refused:?}"
    );
    let taken = update(&task.id, TaskState::Taken(agent("ada")));
    assert_eq!(ada.code(hub, taken), Code::NotAllowed);

    // The owner adds the block without the hub.
    project.write("blocks/mist/block.toml", "name = \"mist\"\n");
    assert!(asked_blocks(&project.root).unwrap().is_empty());
    let done = asked(&mut bob, hub, "mist", "is it there?");
    assert_eq!(
        (done.id.clone(), done.state),
        (task.id.clone(), TaskState::Done)
    );
    // The one who asked hears of it.
    ada.brief(hub);
    assert_eq!(heard_state(&ada, &task.id), Some(TaskState::Done));
    assert!(!ada.brief(hub).tasks.iter().any(|t| t.id == task.id));
    assert_eq!(
        asked(&mut ada, hub, "mist", "and now?").state,
        TaskState::Done
    );

    // Without the block, a new request starts.
    std::fs::remove_dir_all(project.root.join("blocks")).unwrap();
    let again = asked(&mut ada, hub, "mist", "it went away");
    assert_ne!(again.id, task.id);
    assert_eq!(again.state, TaskState::Open);
}

#[test]
fn a_coordinator_refuses_a_request_and_the_agent_hears_it() {
    let project = Project::new(&[("project.toml", PROJECT)]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let mut cora = Agent::join(hub, "cora");
    let task = asked(&mut ada, hub, "mist", "fog");
    let refused = bob
        .call(hub, update(&task.id, TaskState::Dropped))
        .unwrap_err();
    assert_eq!(refused.code, Code::NotAllowed);
    assert!(
        refused.message.contains("only a coordinator"),
        "{refused:?}"
    );
    assert_eq!(
        ada.code(hub, update(&task.id, TaskState::Dropped)),
        Code::NotAllowed
    );

    cora.call(hub, update(&task.id, TaskState::Dropped))
        .unwrap();
    ada.brief(hub);
    assert_eq!(heard_state(&ada, &task.id), Some(TaskState::Dropped));
    // Bob didn't ask, so it isn't news for him.
    bob.brief(hub);
    assert_eq!(heard_state(&bob, &task.id), None);
    assert!(asked_blocks(&project.root).unwrap().is_empty());

    // An ordinary task goes on as before.
    let plain = Request::AddTask {
        title: text("tidy"),
        done_when: text("tidy"),
    };
    let Ok(Reply::TaskAdded { task: plain }) = ada.call(hub, plain) else {
        panic!("no task");
    };
    ada.call(hub, update(&plain, TaskState::Done)).unwrap();
}

#[test]
fn a_request_holds_a_plain_name_and_a_short_reason() {
    let project = Project::new(&[("project.toml", PROJECT)]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let long = "a".repeat(41);
    let names = [
        "",
        "Mist",
        "-mist",
        "1mist",
        "mi st",
        "mi/st",
        "mist\u{1b}[2J",
        "mïst",
        &long,
    ];
    for name in names {
        assert!(!is_block_name(name), "{name}");
        let refused = ada.call(hub, ask(name, "fog")).unwrap_err();
        assert_eq!(refused.code, Code::BadRequest, "{name}");
        assert!(refused.message.contains("such as `mist`"), "{refused:?}");
    }
    assert!(is_block_name(&"a".repeat(40)) && is_block_name("mist-2"));
    let refused = ada.call(hub, ask("mist", &"w".repeat(501))).unwrap_err();
    assert_eq!(refused.code, Code::BadRequest);
    assert!(refused.message.contains("at most 500 bytes"), "{refused:?}");
    let refused = ada
        .call(hub, ask("mist", &"w".repeat(9 << 10)))
        .unwrap_err();
    assert_eq!(refused.code, Code::BadRequest);
    assert!(project.files(".kepler/tasks").is_empty());

    // A player only plays.
    let mut pat = Agent::join(hub, "pat");
    assert_eq!(pat.code(hub, ask("mist", "fog")), Code::NotAllowed);

    // A block that the project has already needs no request.
    project.write("blocks/fog/block.toml", "name = \"fog\"\n");
    let refused = ada.call(hub, ask("fog", "fog")).unwrap_err();
    assert!(
        refused.message.contains("has the block already"),
        "{refused:?}"
    );
    // A file where the folder would be is no block.
    project.write("blocks/smoke", "");
    assert_eq!(asked(&mut ada, hub, "smoke", "x").state, TaskState::Open);
}

#[test]
fn a_game_without_project_toml_takes_blocks_as_edits() {
    let project = Project::new(&[("effects/burn.json", "{}")]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let refused = ada.call(hub, ask("mist", "fog")).unwrap_err();
    assert_eq!(refused.code, Code::BadRequest);
    assert!(refused.message.contains("no project.toml"), "{refused:?}");
    assert!(asked_blocks(&project.root).unwrap().is_empty());
}

#[test]
fn each_agent_and_all_together_have_few_open_requests() {
    let project = Project::new(&[("project.toml", PROJECT)]);
    let names: Vec<_> = (0..10).map(|i| format!("a{i}")).collect();
    let config = Config {
        members: names
            .iter()
            .map(|name| Member {
                agent: agent(name),
                roles: vec![Role::Author],
                writes: vec![pattern("**")],
            })
            .collect(),
        lease: support::LEASE,
    };
    let clock = Box::new(project.clock.clone());
    let hub = &mut Hub::open(Box::new(project.folder()), clock, config).unwrap();
    let mut agents: Vec<_> = names.iter().map(|name| join(hub, name)).collect();
    for (i, agent) in agents.iter_mut().take(8).enumerate() {
        for j in 0..8 {
            asked(agent, hub, &format!("b{i}-{j}"), "why");
        }
    }
    let refused = agents[0].call(hub, ask("one-more", "why")).unwrap_err();
    assert_eq!(refused.code, Code::NotAllowed);
    assert!(
        refused.message.contains("you have 8 open requests"),
        "{refused:?}"
    );
    let refused = agents[8].call(hub, ask("one-more", "why")).unwrap_err();
    assert_eq!(refused.code, Code::NotAllowed);
    assert!(refused.message.contains("64 open requests"), "{refused:?}");
    // An open one that is asked for again is no new request.
    assert_eq!(asked(&mut agents[9], hub, "b0-0", "me too").by, agent("a0"));
    assert_eq!(asked_blocks(&project.root).unwrap().len(), 64);
}

fn join(hub: &mut Hub, name: &str) -> Agent {
    match support::call(hub, None, support::open(name, Role::Author)) {
        (Ok(Reply::Opened { session }), inbox) => Agent { session, inbox },
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_request_written_by_hand_is_checked() {
    let project = Project::new(&[("project.toml", PROJECT)]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let task = asked(&mut ada, hub, "mist", "fog");
    let file = format!(".kepler/tasks/{}.json", task.id);
    let mut json = project.json(&file).unwrap();
    json["block"] = "mist; rm -rf ~".into();
    project.write(&file, &json.to_string());
    let broken = asked_blocks(&project.root).unwrap_err();
    assert!(
        broken.contains(&file) && broken.contains("Repair or remove it"),
        "{broken}"
    );
    let refused = ada.call(hub, Request::Brief {}).unwrap_err();
    assert_eq!(refused.code, Code::Internal);
    assert!(refused.message.contains(&file), "{refused:?}");

    project.write(&file, "not json");
    assert!(asked_blocks(&project.root).unwrap_err().contains(&file));
    // A task that isn't a request, and a file that isn't a task, are no business of the owner.
    std::fs::remove_file(project.root.join(&file)).unwrap();
    project.write(".kepler/tasks/notes.txt", "hello");
    assert!(asked_blocks(&project.root).unwrap().is_empty());
}

#[test]
fn the_owner_refuses_in_the_files_and_the_agent_hears_it() {
    let project = Project::new(&[("project.toml", PROJECT)]);
    let mut hub = project.open();
    let mut ada = Agent::join(&mut hub, "ada");
    let task = asked(&mut ada, &mut hub, "mist", "fog");
    let wrong = refuse_block(&project.root, "mist; rm").unwrap_err();
    assert!(wrong.contains("no name of a block"), "{wrong}");
    let none = refuse_block(&project.root, "fog").unwrap_err();
    assert!(none.contains("no agent asks for the block fog"), "{none}");

    let refused = refuse_block(&project.root, "mist").unwrap();
    assert_eq!(refused.len(), 1);
    assert_eq!(
        (&refused[0].id, &refused[0].state),
        (&task.id, &TaskState::Dropped)
    );
    assert!(asked_blocks(&project.root).unwrap().is_empty());
    assert!(refuse_block(&project.root, "mist").is_err());
    assert!(
        project
            .files(".kepler/tasks")
            .iter()
            .all(|f| f.ends_with(".json"))
    );
    // The running hub takes the file over at the next brief, and the one after brings the news.
    ada.brief(&mut hub);
    ada.brief(&mut hub);
    assert_eq!(heard_state(&ada, &task.id), Some(TaskState::Dropped));

    // Asking again after a refusal is a new request.
    let again = asked(&mut ada, &mut hub, "mist", "fog, please");
    assert_ne!(again.id, task.id);
    // Without a running hub, one that starts takes the refusal over.
    drop(hub);
    refuse_block(&project.root, "mist").unwrap();
    let mut hub = project.open();
    let mut ada = Agent::join(&mut hub, "ada");
    assert!(!ada.brief(&mut hub).tasks.iter().any(|t| t.id == again.id));
    let refused = asked(&mut ada, &mut hub, "mist", "third time");
    assert_ne!(refused.id, again.id);
}

#[test]
fn asking_sees_a_refusal_in_the_files_and_a_block_added_after_all() {
    let project = Project::new(&[("project.toml", PROJECT)]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let mut cora = Agent::join(hub, "cora");
    // A refusal in the files counts before the answer: no stale open request.
    let task = asked(&mut ada, hub, "mist", "fog");
    refuse_block(&project.root, "mist").unwrap();
    let new = asked(&mut bob, hub, "mist", "fog too");
    assert_ne!(new.id, task.id);
    assert_eq!(new.by, agent("bob"));

    // The owner refuses, then adds the block after all: it is there, whatever the request says.
    // And the refusal in the file stays.
    cora.call(hub, update(&new.id, TaskState::Dropped)).unwrap();
    project.write("blocks/mist/block.toml", "name = \"mist\"\n");
    let refused = ada.call(hub, ask("mist", "and now?")).unwrap_err();
    assert!(
        refused.message.contains("has the block already"),
        "{refused:?}"
    );
    let file = format!(".kepler/tasks/{}.json", new.id);
    assert_eq!(project.json(&file).unwrap()["state"], "dropped");
}

#[test]
fn a_coordinator_refuses_only_an_open_request() {
    let project = Project::new(&[("project.toml", PROJECT)]);
    let hub = &mut project.open();
    let (mut ada, mut cora) = (Agent::join(hub, "ada"), Agent::join(hub, "cora"));
    let task = asked(&mut ada, hub, "mist", "fog");
    project.write("blocks/mist/block.toml", "name = \"mist\"\n");
    assert_eq!(
        asked(&mut ada, hub, "mist", "there?").state,
        TaskState::Done
    );
    let refused = cora
        .call(hub, update(&task.id, TaskState::Dropped))
        .unwrap_err();
    assert_eq!(refused.code, Code::NotAllowed);
    assert!(
        refused.message.contains("only an open request"),
        "{refused:?}"
    );
    assert_eq!(
        asked(&mut ada, hub, "mist", "still?").state,
        TaskState::Done
    );

    // Nobody asked or read a brief since the owner added it: the block still counts.
    let task = asked(&mut ada, hub, "moss", "green");
    project.write("blocks/moss/block.toml", "name = \"moss\"\n");
    assert_eq!(
        cora.code(hub, update(&task.id, TaskState::Dropped)),
        Code::NotAllowed
    );
    ada.brief(hub);
    assert_eq!(heard_state(&ada, &task.id), Some(TaskState::Done));
}

#[cfg(unix)]
mod links {
    use std::{fs, os::unix::fs::symlink};

    use super::*;

    const ID: &str = "id-1";

    fn task_json() -> String {
        format!(
            r#"{{"id":"{ID}","by":"ada","title":{{"untrustedText":"fog"}},"doneWhen":{{"untrustedText":"x"}},"state":"open","block":"mist"}}"#
        )
    }

    /// A project that somebody else made, and a file outside it.
    fn project_and_outside() -> (Project, Project) {
        let project = Project::new(&[("project.toml", PROJECT)]);
        let outside = Project::new(&[("secret.txt", "mine\n")]);
        (project, outside)
    }

    #[test]
    fn a_link_where_refuse_writes_first_is_not_followed() {
        let (project, outside) = project_and_outside();
        project.write(&format!(".kepler/tasks/{ID}.json"), &task_json());
        fs::create_dir_all(project.root.join(".kepler/local")).unwrap();
        let secret = outside.root.join("secret.txt");
        let first = project.root.join(format!(".kepler/local/refused-{ID}"));
        symlink(&secret, &first).unwrap();
        // Where the first version of `kepler block refuse` wrote.
        symlink(
            &secret,
            project.root.join(format!(".kepler/tasks/.{ID}.json.new")),
        )
        .unwrap();
        let refused = refuse_block(&project.root, "mist").unwrap();
        assert_eq!(refused[0].state, TaskState::Dropped);
        assert_eq!(outside.text("secret.txt").unwrap(), "mine\n");
        // It went through that path: the link is gone.
        assert!(fs::symlink_metadata(&first).is_err());
        let file = project.json(&format!(".kepler/tasks/{ID}.json")).unwrap();
        assert_eq!(file["state"], "dropped");
    }

    #[test]
    fn a_folder_of_tasks_that_is_a_link_is_refused() {
        let (project, outside) = project_and_outside();
        outside.write(&format!("tasks/{ID}.json"), &task_json());
        fs::create_dir_all(project.root.join(".kepler")).unwrap();
        symlink(
            outside.root.join("tasks"),
            project.root.join(".kepler/tasks"),
        )
        .unwrap();
        for why in [
            asked_blocks(&project.root).unwrap_err(),
            refuse_block(&project.root, "mist").unwrap_err(),
        ] {
            assert!(
                why.contains(".kepler/tasks: the hub doesn't follow links"),
                "{why}"
            );
        }
        assert_eq!(
            outside.text(&format!("tasks/{ID}.json")).unwrap(),
            task_json()
        );
    }

    #[test]
    fn a_task_file_that_is_a_link_is_refused() {
        let (project, outside) = project_and_outside();
        outside.write("task.json", &task_json());
        fs::create_dir_all(project.root.join(".kepler/tasks")).unwrap();
        let file = project.root.join(format!(".kepler/tasks/{ID}.json"));
        symlink(outside.root.join("task.json"), file).unwrap();
        let why = refuse_block(&project.root, "mist").unwrap_err();
        assert!(
            why.contains(&format!(".kepler/tasks/{ID}.json isn't a file")),
            "{why}"
        );
        assert_eq!(outside.text("task.json").unwrap(), task_json());
        // And `.kepler` itself.
        let other = Project::new(&[("project.toml", PROJECT)]);
        symlink(project.root.join(".kepler"), other.root.join(".kepler")).unwrap();
        let why = asked_blocks(&other.root).unwrap_err();
        assert!(why.contains(".kepler is a link"), "{why}");
    }
}
