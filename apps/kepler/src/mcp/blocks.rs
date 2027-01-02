//! The `block` tool: a block comes into the game as one edit through the hub.
//!
//! The game is what the hub has, in the agent's workspace if it is in one. `kepler-blocks` plans the
//! change as for `kepler block`, and the plan becomes one edit. So the hub sees conflicts, the log
//! keeps who added the block and why, and `submit` runs its playtests with the others.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path as Folder,
};

use kepler_blocks::{
    Block, Edit as Step, Game, NotUpdated, Origin, Plan, Refused, Registry, Side, Targets, add,
    update,
};
use kepler_hub::{read_document, write_document};
use kepler_protocol::{
    Data, Document, NonEmpty, Path, Pattern, Revision, Text, WorkspaceId,
    edit::{Change, Edit},
    hub::{Reply, Request},
};
use serde_json::Value;

use crate::block::{added, conflicts, updated};
use crate::show::quote;

/// The folders of a game that a block reads or writes.
const FOLDERS: [&str; 3] = ["entities/**", "playtests/**", "blocks/**"];
/// The most paths in one list of an edit.
const MOST: usize = 256;
/// The file that makes a folder a project.
const PROJECT: &str = "project.toml";
pub const ODD: &str = "the hub gave an answer that doesn't fit";

pub enum Order {
    Add {
        name: String,
        from: String,
        into: Targets,
    },
    Update {
        name: String,
        from: Option<String>,
        sides: BTreeMap<String, Side>,
    },
}

/// The game as the hub has it.
pub struct Seen {
    game: Game,
    revision: Revision,
    /// The YAML files with several documents. The hub keeps them so when it writes them again.
    several: BTreeSet<String>,
}

/// Whether the hub can add a block to the game in `folder`.
///
/// A project keeps a block in `blocks/<name>/` with its `block.toml`, and names it in
/// `project.toml`. The hub holds no TOML, so an edit can't do that, and the way of a game without
/// `project.toml` would put the block where the project doesn't play it.
///
/// # Errors
/// If it is a project. The error says what to do instead.
pub fn not_a_project(folder: &Folder) -> Result<(), String> {
    if !folder.join(PROJECT).is_file() {
        return Ok(());
    }
    Err(format!(
        "nothing changed: this game is a project, which keeps a block in blocks/<name>/ and names \
         it in {PROJECT}. Ask its owner for the block: call `block` with `do: ask`, its \
         `name` and `why`. The owner adds it with `kepler block add`"
    ))
}

/// Reads the documents of the game. `ask` sends a request to the hub.
pub fn read(
    ask: &mut impl FnMut(Request) -> Result<Reply, String>,
    workspace: Option<&WorkspaceId>,
) -> Result<Seen, String> {
    let mut documents = BTreeMap::new();
    let mut revision = None;
    for pattern in FOLDERS {
        let pattern = Pattern::parse(pattern).map_err(|e| e.to_string())?;
        let list = Request::List {
            documents: pattern,
            workspace: workspace.cloned(),
        };
        let Reply::Documents {
            revision: now,
            documents: found,
        } = ask(list)?
        else {
            return Err(ODD.into());
        };
        // The oldest, so that each later change is a conflict.
        revision = Some(revision.map_or(now, |old: Revision| old.min(now)));
        documents.extend(found.into_iter().map(|path| (path.to_string(), path)));
    }
    let mut files = BTreeMap::new();
    let mut several = BTreeSet::new();
    for (doc, path) in &documents {
        let text = if is_text(doc) {
            let document = Document::try_from(path.clone()).map_err(|e| e.to_string())?;
            let request = Request::ReadText {
                document,
                workspace: workspace.cloned(),
            };
            match ask(request)? {
                Reply::Text { text, .. } => text,
                _ => return Err(ODD.into()),
            }
        } else {
            let paths = NonEmpty::new(vec![path.clone()]).ok_or(ODD)?;
            let request = Request::Read {
                paths,
                workspace: workspace.cloned(),
            };
            let Reply::Values { values, .. } = ask(request)? else {
                return Err(ODD.into());
            };
            let value = values.into_iter().next().and_then(|read| read.value);
            match value {
                Some(value) => {
                    let text = render(doc, &value)
                        .ok_or_else(|| format!("{doc}: the hub can't write it"))?;
                    if write_document(doc, &value).as_deref() != Some(&*text) {
                        several.insert(doc.clone());
                    }
                    Some(text)
                }
                None => None,
            }
        };
        // It went away in the meantime. The edit names it, so that is a conflict.
        if let Some(text) = text {
            files.insert(doc.clone(), text);
        }
    }
    Ok(Seen {
        game: Game::through_hub(files, form),
        revision: revision.ok_or(ODD)?,
        several,
    })
}

/// The edit that adds or updates a block, if there is anything to do, and what to say about it. The
/// error is for the agent, and says that nothing happened.
///
/// `hub` is there if the hub runs on another machine. Then a registry that is a folder of the
/// project comes through it. A git address or an absolute folder is still read on this machine.
pub fn plan(
    order: Order,
    seen: &Seen,
    project: &Folder,
    hub: Option<&mut Ask<'_>>,
) -> Result<(Option<Edit>, String), String> {
    let refused = |why: Refused| format!("nothing changed: {}", quote_lines(&why.to_string()));
    let (name, plan, said) = match order {
        Order::Add { name, from, into } => {
            let (block, origin) = fetch(&from, &name, project, hub)?;
            let plan = add(&block, &seen.game, &origin, &into).map_err(refused)?;
            let said = added(&block, &plan);
            (name, plan, said)
        }
        Order::Update { name, from, sides } => {
            let kept = seen.game.kept(&name).map_err(refused)?;
            let from = from.as_ref().unwrap_or(&kept.origin.from);
            let (block, origin) = fetch(from, &name, project, hub)?;
            match update(&block, &seen.game, &origin, &sides) {
                Ok(done) if done.plan.edits.is_empty() => return Ok((None, updated(&name, &done))),
                Ok(done) => {
                    let said = updated(&name, &done);
                    (name, done.plan, said)
                }
                Err(NotUpdated::Refused(why)) => return Err(refused(why)),
                Err(NotUpdated::Conflicts(all)) => {
                    return Err(conflicts(&name, &all, "`mine` or `theirs`"));
                }
            }
        }
    };
    let edit = edit(&name, &plan, seen)?;
    Ok((Some(edit), said))
}

/// Sends a request to the hub.
pub type Ask<'a> = dyn FnMut(Request) -> Result<Reply, String> + 'a;

/// A block, and where it comes from. The error is for the agent.
fn fetch(
    from: &str,
    name: &str,
    project: &Folder,
    hub: Option<&mut Ask<'_>>,
) -> Result<(Block, Origin), String> {
    let refused = |why: Refused| format!("nothing changed: {}", quote_lines(&why.to_string()));
    let is_here = Registry::is_address(from) || Folder::new(from).is_absolute();
    if let Some(ask) = hub.filter(|_| !is_here) {
        let registry = Path::parse(from).map_err(|bad| {
            format!(
                "nothing changed: {} is no folder of the project ({}). Name one like `registry`, \
                 an absolute folder on this machine, or a git address",
                quote(from),
                bad.reason
            )
        })?;
        // The protocol refuses these, so the hub would only say that the call doesn't parse.
        let first = registry.doc().split('/').next().unwrap_or_default();
        let wrong = if !registry.pointer().is_empty() {
            Some("a registry is a folder, without `#`")
        } else if first.eq_ignore_ascii_case(".kepler") {
            Some("`.kepler` belongs to the hub")
        } else {
            None
        };
        if let Some(wrong) = wrong {
            return Err(format!("nothing changed: {}: {wrong}", quote(from)));
        }
        let request = Request::ReadBlock {
            registry,
            name: name.into(),
        };
        let files = match ask(request) {
            Ok(Reply::Block { files }) => files,
            Ok(_) => return Err(ODD.into()),
            Err(why) => {
                return Err(format!(
                    "nothing changed, the hub read no block from {}: {why}",
                    quote(from)
                ));
            }
        };
        let files = files.ok_or_else(|| {
            format!(
                "nothing changed: there is no block {} in {}, on the hub's machine",
                quote(name),
                quote(from)
            )
        })?;
        let block = Block::from_files(files).map_err(refused)?;
        if block.manifest().name != name {
            return Err(format!(
                "nothing changed: the block in the folder {} says that it is {}",
                quote(name),
                quote(&block.manifest().name)
            ));
        }
        let origin = Origin {
            from: from.into(),
            commit: None,
        };
        return Ok((block, origin));
    }
    // An address isn't quoted: it can have a password and a typing error.
    if !Registry::is_address(from) && !project.join(from).is_dir() {
        let place = if is_here { "" } else { " in the project" };
        return Err(format!(
            "nothing changed: there is no folder {}{place}, on this machine",
            quote(from)
        ));
    }
    let registry = Registry::open_in(from, project).map_err(refused)?;
    let block = registry.read(name).map_err(refused)?;
    Ok((block, registry.origin().clone()))
}

/// Each line of a refusal can quote the block.
fn quote_lines(text: &str) -> String {
    let lines = text.lines().map(quote);
    lines.collect::<Vec<_>>().join("\n")
}

fn edit(name: &str, plan: &Plan, seen: &Seen) -> Result<Edit, String> {
    let mut changes = vec![];
    for step in &plan.edits {
        changes.push(match step {
            // The hub read no other folder, so a file there could replace one that it didn't see.
            Step::File { path, .. } if !is_read(path.doc()) => {
                return Err(format!(
                    "nothing changed: the hub can't hold {path} yet. Use `kepler block` in the \
                     game's folder"
                ));
            }
            Step::File { path, text } if is_text(path.doc()) => Change::SetText {
                path: Document::try_from(path.clone()).map_err(|e| e.to_string())?,
                text: text.clone(),
            },
            // Such as a system's Rust or a shader. The hub holds only documents and texts.
            Step::File { path, .. } if !is_document(path.doc()) => {
                return Err(format!(
                    "nothing changed: the hub can't hold {path} yet. Use `kepler block` in the \
                     game's folder"
                ));
            }
            Step::File { path, text } => {
                let value = read_document(path.doc(), text).and_then(Data::new);
                let value = value.ok_or_else(|| format!("{path}: the hub can't take it"))?;
                // A new file of the hub has one YAML document, so several would become one list.
                if !seen.several.contains(path.doc())
                    && write_document(path.doc(), value.get()) != render(path.doc(), value.get())
                {
                    return Err(format!(
                        "nothing changed: {path} has several YAML documents, and the hub writes a \
                         new file with one. Use `kepler block` in the game's folder"
                    ));
                }
                Change::Set {
                    path: path.clone(),
                    value,
                }
            }
            // `Game::through_hub` takes no block with bytes, so this is a file of the copy at most.
            Step::Bytes { path, .. } => {
                return Err(format!(
                    "nothing changed: the hub can't hold {path} yet. Use `kepler block` in the \
                     game's folder"
                ));
            }
            Step::Remove { path } => Change::Remove { path: path.clone() },
            Step::Value(change) => change.clone(),
        });
    }
    // Only what the plan used, so that a change elsewhere in the game isn't a conflict. The hub
    // checks the whole game anyway, when it applies the edit.
    let reads: BTreeSet<_> = plan
        .edits
        .iter()
        .map(|step| match step {
            Step::File { path, .. } | Step::Bytes { path, .. } | Step::Remove { path } => {
                path.clone()
            }
            // The list that it inserts into, which it checked for the entry. Or the place of a new
            // list, which it checked was empty.
            Step::Value(change) => change.writes(),
        })
        .collect();
    let reads: Vec<_> = reads.into_iter().collect();
    if reads.len() > MOST || changes.len() > MOST {
        return Err(format!(
            "nothing changed: the block changes too many documents for one edit, more than {MOST}. \
             Use `kepler block` in the game's folder"
        ));
    }
    let changes = NonEmpty::new(changes).ok_or("nothing changed: the block changes nothing")?;
    let why = Text::new(format!("the block {name}")).ok_or(ODD)?;
    Ok(Edit {
        base: seen.revision,
        reads,
        changes,
        why,
        links: vec![],
    })
}

/// Whether the hub keeps this file as text.
fn is_text(doc: &str) -> bool {
    let end = doc
        .rsplit_once('.')
        .map(|(_, end)| end.to_ascii_lowercase());
    matches!(end.as_deref(), Some("md" | "txt"))
}

/// Whether `doc` is in one of the folders that [`read`] lists.
fn is_read(doc: &str) -> bool {
    FOLDERS.iter().any(|folder| {
        let folder = folder.trim_end_matches("**");
        doc.starts_with(folder)
    })
}

fn is_document(doc: &str) -> bool {
    let end = doc
        .rsplit_once('.')
        .map(|(_, end)| end.to_ascii_lowercase());
    matches!(end.as_deref(), Some("json" | "yaml" | "yml"))
}

/// What the hub writes for a document of a block.
fn form(doc: &str, text: &str) -> Option<String> {
    render(doc, &read_document(doc, text)?)
}

/// The text of a value as the hub writes it in a new file. In YAML, an array is a file with several
/// documents: those of a game are maps.
fn render(doc: &str, value: &Value) -> Option<String> {
    let yaml = [".yaml", ".yml"].iter().any(|end| {
        let start = doc.len().saturating_sub(end.len());
        doc.get(start..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(end))
    });
    match value {
        Value::Array(several) if yaml && several.len() > 1 => {
            let texts = several.iter().map(|one| write_document(doc, one));
            Some(texts.collect::<Option<Vec<_>>>()?.join("---\n"))
        }
        one => write_document(doc, one),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use kepler_hub::{Config, Folder as Disk, Host, Hub, Member};
    use kepler_protocol::{
        AgentId, Data, VERSION,
        edit::Outcome,
        hub::{Call, FromHub, Role},
    };
    use serde_json::json;

    use super::*;

    struct Clock(u64);

    impl Host for Clock {
        fn now(&mut self) -> u64 {
            1
        }

        fn id(&mut self) -> String {
            self.0 += 1;
            format!("id-{}", self.0)
        }
    }

    /// Calls the hub as `session`, or opens one for that agent.
    fn call(hub: &mut Hub, session: &str, request: Request) -> Result<Reply, String> {
        let session =
            (!session.is_empty()).then(|| serde_json::from_value(json!(session)).unwrap());
        match hub.call(Call {
            id: 1,
            session,
            request,
        }) {
            FromHub::Reply { result, .. } => result.map_err(|refusal| refusal.message),
            other => panic!("{other:?}"),
        }
    }

    fn open(hub: &mut Hub, agent: &str) -> String {
        let request = Request::Open {
            version: VERSION,
            agent: AgentId(agent.into()),
            role: Role::Author,
            goal: Text::new("a goal").unwrap(),
        };
        match call(hub, "", request) {
            Ok(Reply::Opened { session }) => session.id.0,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn only_a_change_to_what_the_block_uses_is_a_conflict() {
        let root = std::env::temp_dir().join(format!("kepler-blocks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let files = [
            (
                "entities/mover.json",
                r#"{ "kind": "GameplayController", "name": "Mover", "attributeSets": [{ "name": "Vitals" }] }"#,
            ),
            (
                "entities/vitals.json",
                r#"{ "kind": "AttributeSet", "name": "Vitals", "attributes": [{ "name": "Health", "defaultBaseValue": 100 }] }"#,
            ),
            (
                "registry/mist/block.toml",
                "name = \"mist\"\nversion = \"1.0.0\"\nabout = \"Hot.\"\nlicense = \"MIT\"\n\
                 adds = [\"entities/heat.yaml\"]\n\n[[insert]]\ninto = \"controller\"\n\
                 list = \"ownedTags\"\nvalue = \"Zone.Hot\"\n",
            ),
            ("registry/mist/KB.md", "# Mist\n"),
            (
                "registry/mist/entities/heat.yaml",
                "kind: TagRegistry\ntags:\n  - tag: Zone.Hot\n    description: Hot\n",
            ),
        ];
        for (file, text) in files {
            fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            fs::write(root.join(file), text).unwrap();
        }
        let member = |name: &str| Member {
            agent: AgentId(name.into()),
            roles: vec![Role::Author],
            writes: vec![Pattern::parse("**").unwrap()],
        };
        let config = Config {
            members: vec![member("ada"), member("bob")],
            lease: 600,
        };
        let disk = Box::new(Disk::open(&root).unwrap());
        let mut hub = Hub::open(disk, Box::new(Clock(0)), config).unwrap();
        let ada = open(&mut hub, "ada");
        let bob = open(&mut hub, "bob");

        let set = |hub: &mut Hub, session: &str, at: &str, value, base| {
            let change = Change::Set {
                path: Path::parse(at).unwrap(),
                value: Data::new(value).unwrap(),
            };
            let edit = Edit {
                base,
                reads: vec![],
                changes: NonEmpty::new(vec![change]).unwrap(),
                why: Text::new("a change").unwrap(),
                links: vec![],
            };
            let request = Request::Edit {
                edit,
                workspace: None,
            };
            match call(hub, session, request) {
                Ok(Reply::Edited { outcome }) => outcome,
                other => panic!("{other:?}"),
            }
        };
        let add = |hub: &mut Hub, seen: &Seen| {
            let into = Targets {
                controller: Some("Mover".into()),
                ..Targets::default()
            };
            let order = Order::Add {
                name: "mist".into(),
                from: "registry".into(),
                into,
            };
            let (edit, _) = plan(order, seen, &root, None).unwrap();
            let edit = edit.unwrap();
            let request = Request::Edit {
                edit: edit.clone(),
                workspace: None,
            };
            match call(hub, &ada, request) {
                Ok(Reply::Edited { outcome }) => (edit, outcome),
                other => panic!("{other:?}"),
            }
        };

        // The list that the block inserts into.
        let seen = read(&mut |request| call(&mut hub, &ada, request), None).unwrap();
        let tags = "entities/mover.json#/ownedTags";
        let theirs = set(&mut hub, &bob, tags, json!([]), seen.revision);
        assert!(matches!(theirs, Outcome::Applied { .. }), "{theirs:?}");
        let (_, outcome) = add(&mut hub, &seen);
        assert!(matches!(outcome, Outcome::Conflict { .. }), "{outcome:?}");

        // A value beside it, in the same document.
        let seen = read(&mut |request| call(&mut hub, &ada, request), None).unwrap();
        let note = "entities/mover.json#/note";
        let theirs = set(&mut hub, &bob, note, json!("mine"), seen.revision);
        assert!(matches!(theirs, Outcome::Applied { .. }), "{theirs:?}");
        let (edit, outcome) = add(&mut hub, &seen);
        let _ = fs::remove_dir_all(&root);
        assert!(matches!(outcome, Outcome::Applied { .. }), "{outcome:?}");
        let reads: Vec<_> = edit.reads.iter().map(Path::to_string).collect();
        assert!(reads.contains(&tags.to_owned()), "{reads:?}");
        assert!(
            reads.contains(&"entities/heat.yaml".to_owned()),
            "{reads:?}"
        );
        assert!(
            !reads.iter().any(|read| read == "entities/mover.json"),
            "{reads:?}"
        );
        assert!(
            !reads.iter().any(|read| read.starts_with("entities/vitals")),
            "{reads:?}"
        );
    }

    #[test]
    fn a_registry_of_the_project_comes_through_a_hub_on_another_machine() {
        let mist = [
            (
                "block.toml",
                "name = \"mist\"\nversion = \"1.0.0\"\nabout = \"Hot.\"\nlicense = \"MIT\"\nadds = [\"entities/heat.yaml\"]\n",
            ),
            ("KB.md", "# Mist\n"),
            (
                "entities/heat.yaml",
                "kind: TagRegistry\ntags:\n  - tag: Zone.Hot\n    description: Hot\n",
            ),
        ];
        let mist: BTreeMap<String, String> = mist.map(|(a, b)| (a.to_owned(), b.to_owned())).into();
        let here = Folder::new("/nowhere-at-all");
        let fetch_with = |from: &str, name: &str, reply: Result<Reply, String>| {
            let mut asked = vec![];
            let mut ask = |request: Request| {
                asked.push(request);
                reply.clone()
            };
            let fetched = fetch(from, name, here, Some(&mut ask))
                .map(|(block, origin)| (block.manifest().name.clone(), origin));
            (fetched, asked)
        };
        let block = |files: Option<BTreeMap<String, String>>| Ok(Reply::Block { files });

        let (fetched, asked) = fetch_with("registry", "mist", block(Some(mist.clone())));
        let origin = Origin {
            from: "registry".into(),
            commit: None,
        };
        assert_eq!(fetched, Ok(("mist".into(), origin)));
        let expected = Request::ReadBlock {
            registry: Path::parse("registry").unwrap(),
            name: "mist".into(),
        };
        assert_eq!(asked, [expected]);

        let why = fetch_with("registry", "mist", block(None)).0.unwrap_err();
        assert!(
            why.contains("no block \"mist\" in \"registry\", on the hub's machine"),
            "{why}"
        );
        let why = fetch_with("nowhere", "mist", Err("refused: no".into()))
            .0
            .unwrap_err();
        assert!(
            why.contains("the hub read no block from \"nowhere\": refused: no"),
            "{why}"
        );
        let why = fetch_with("registry", "ice", block(Some(mist)))
            .0
            .unwrap_err();
        assert!(why.contains("says that it is \"mist\""), "{why}");
        let why = fetch_with("registry", "mist", Ok(Reply::Done))
            .0
            .unwrap_err();
        assert_eq!(why, ODD);
        let (fetched, asked) = fetch_with("../registry", "mist", Ok(Reply::Done));
        assert!(fetched.unwrap_err().contains("is no folder of the project"));
        assert!(asked.is_empty());
        for (from, why) in [
            (".Kepler/registry", "`.kepler` belongs to the hub"),
            ("registry#/mist", "without `#`"),
        ] {
            let (fetched, asked) = fetch_with(from, "mist", Ok(Reply::Done));
            let fetched = fetched.unwrap_err();
            assert!(fetched.contains(why), "{fetched}");
            assert!(asked.is_empty());
        }
        let wrong = fetch_with("registry", "mist", block(Some(BTreeMap::new())));
        assert!(wrong.0.unwrap_err().starts_with("nothing changed: "));

        // An absolute folder is on this machine, as without a hub there.
        let (fetched, asked) = fetch_with("/nowhere-at-all/registry", "mist", Ok(Reply::Done));
        let why = fetched.unwrap_err();
        assert!(
            why.contains("\"/nowhere-at-all/registry\", on this machine"),
            "{why}"
        );
        assert!(asked.is_empty());
        let why = fetch("registry", "mist", here, None).unwrap_err();
        assert!(
            why.contains("\"registry\" in the project, on this machine"),
            "{why}"
        );
    }

    #[test]
    fn the_hub_takes_no_file_that_is_not_a_document_or_a_text() {
        let seen = Seen {
            game: Game::default(),
            revision: Revision(0),
            several: BTreeSet::new(),
        };
        for doc in [
            "shaders/glow.wgsl",
            "systems/glow/Cargo.toml",
            "models/glow.gltf",
        ] {
            let plan = Plan {
                edits: vec![Step::File {
                    path: Path::parse(doc).unwrap(),
                    text: "text".into(),
                }],
                ..Plan::default()
            };
            let why = edit("glow", &plan, &seen).unwrap_err();
            assert!(
                why.contains(&format!("the hub can't hold {doc} yet")),
                "{why}"
            );
        }
    }

    #[test]
    fn the_hub_takes_no_document_in_a_folder_that_it_did_not_read() {
        let seen = Seen {
            game: Game::default(),
            revision: Revision(0),
            several: BTreeSet::new(),
        };
        // A file of bytes, as in a copy, which the hub can't hold.
        let plan = Plan {
            edits: vec![Step::Bytes {
                path: Path::parse("blocks/glow/models/glow.glb").unwrap(),
                bytes: b"glTF".to_vec(),
            }],
            ..Plan::default()
        };
        let why = edit("glow", &plan, &seen).unwrap_err();
        assert!(why.contains("the hub can't hold"), "{why}");
        // `read` doesn't list these, so a screen that is already there would be replaced.
        for doc in ["ui/hud.json", "input/keys.json", "render/glow.toml"] {
            let plan = Plan {
                edits: vec![Step::File {
                    path: Path::parse(doc).unwrap(),
                    text: "{}".into(),
                }],
                ..Plan::default()
            };
            let why = edit("glow", &plan, &seen).unwrap_err();
            assert!(
                why.contains(&format!("the hub can't hold {doc} yet")),
                "{why}"
            );
        }
    }

    #[test]
    fn a_document_has_one_form_that_comes_back() {
        let yaml = "# A comment\nname: A\nlist: [1, 2]\n---\nname: B\n";
        let formed = form("a.yaml", yaml).unwrap();
        assert!(
            !formed.contains('#') && formed.contains("---\n"),
            "{formed}"
        );
        assert_eq!(form("a.yaml", &formed).as_deref(), Some(&*formed));
        assert_eq!(
            read_document("a.yaml", &formed),
            read_document("a.yaml", yaml)
        );
        let json = "{\"b\": 1, \"a\": [true]}";
        let formed = form("a.json", json).unwrap();
        assert_eq!(form("a.json", &formed).as_deref(), Some(&*formed));
        assert_eq!(form("a.json", "{"), None);
    }
}
