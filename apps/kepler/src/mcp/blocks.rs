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
    Edit as Step, Game, NotUpdated, Plan, Refused, Registry, Side, Targets, add, update,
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
const ODD: &str = "the hub gave an answer that doesn't fit";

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
    documents: Vec<Path>,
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
                Some(value) => Some(
                    render(doc, &value).ok_or_else(|| format!("{doc}: the hub can't write it"))?,
                ),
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
        documents: documents.into_values().collect(),
    })
}

/// The edit that adds or updates a block, if there is anything to do, and what to say about it. The
/// error is for the agent, and says that nothing happened.
pub fn plan(order: Order, seen: &Seen, project: &Folder) -> Result<(Option<Edit>, String), String> {
    let refused = |why: Refused| format!("nothing changed: {}", quote_lines(&why.to_string()));
    let open = |from: &str| Registry::open_in(from, project).map_err(refused);
    let (name, plan, said) = match order {
        Order::Add { name, from, into } => {
            let registry = open(&from)?;
            let block = registry.read(&name).map_err(refused)?;
            let plan = add(&block, &seen.game, registry.origin(), &into).map_err(refused)?;
            let said = added(&block, &plan);
            (name, plan, said)
        }
        Order::Update { name, from, sides } => {
            let kept = seen.game.kept(&name).map_err(refused)?;
            let registry = open(from.as_ref().unwrap_or(&kept.origin.from))?;
            let block = registry.read(&name).map_err(refused)?;
            match update(&block, &seen.game, registry.origin(), &sides) {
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

/// Each line of a refusal can quote the block.
fn quote_lines(text: &str) -> String {
    let lines = text.lines().map(quote);
    lines.collect::<Vec<_>>().join("\n")
}

fn edit(name: &str, plan: &Plan, seen: &Seen) -> Result<Edit, String> {
    let mut changes = vec![];
    for step in &plan.edits {
        changes.push(match step {
            Step::File { path, text } if is_text(path.doc()) => Change::SetText {
                path: Document::try_from(path.clone()).map_err(|e| e.to_string())?,
                text: text.clone(),
            },
            Step::File { path, text } => {
                let value = read_document(path.doc(), text).and_then(Data::new);
                let value = value.ok_or_else(|| format!("{path}: the hub can't take it"))?;
                Change::Set {
                    path: path.clone(),
                    value,
                }
            }
            Step::Remove { path } => Change::Remove { path: path.clone() },
            Step::Value(change) => change.clone(),
        });
    }
    // Each document of the game says something about what may come in. What the edit writes, the
    // hub checks anyway.
    let written: BTreeSet<_> = plan.texts.keys().map(String::as_str).collect();
    let reads = seen.documents.iter();
    let reads: Vec<_> = reads
        .filter(|path| !written.contains(path.doc()))
        .cloned()
        .collect();
    if reads.len() > MOST || changes.len() > MOST {
        return Err(format!(
            "nothing changed: the game has too many documents for one edit, more than {MOST}. Use \
             `kepler block` in its folder"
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
    use super::*;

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
