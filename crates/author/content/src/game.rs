//! From the documents of a game to what the engine runs.

use crate::convert::convert;
use crate::fields::Found;
use crate::{Document, Kind, Problem, Report, Scene, links};
use kepler_ugas::content::{Content, Definitions};

/// Everything that the documents of a game say.
#[derive(Clone, Debug)]
pub struct Game {
    /// [`Content::new`] takes these, without an error or a warning. They have one more controller
    /// for each placement that changes its own, and one more effect for the tags of each region.
    pub definitions: Definitions,
    pub scenes: Vec<Scene>,
    /// All documents, by kind and then by name. Read here what isn't converted: everything about
    /// input, and what is only for people and tools, such as `metadata` and `category`.
    pub documents: Vec<Document>,
}

/// What [`load`] makes of the documents.
#[derive(Clone, Debug)]
pub struct Load {
    /// `None` if there are problems.
    pub game: Option<Game>,
    /// Everything that is wrong, by text and document.
    pub problems: Vec<Problem>,
    /// What an author should know but doesn't have to change.
    pub notes: Vec<Problem>,
    /// Whether there are more problems or notes than these.
    pub more: bool,
}

/// Loads a game from the reports of all its documents, in any order: the same documents always give
/// the same game.
///
/// It is refused if a document has a problem, uses a name that nothing has, or asks for something
/// that this version of Kepler can't do. What changes nothing in the simulation yet, such as
/// `replicationMode`, is a note.
#[must_use]
pub fn load(reports: Vec<Report>) -> Load {
    let mut documents = Vec::new();
    let mut refused = Vec::new();
    let mut problems = Vec::new();
    let mut notes = Vec::new();
    let mut more = false;
    for report in reports {
        documents.extend(report.documents);
        refused.extend(report.refused);
        problems.extend(report.problems);
        notes.extend(report.notes);
        more |= report.more;
    }
    documents.sort_by(|a, b| {
        let key = |d: &Document| (d.kind, d.index);
        let (x, y) = (key(a), key(b));
        (x.0, a.name(), &a.source, x.1).cmp(&(y.0, b.name(), &b.source, y.1))
    });

    let mut found = Found::default();
    links::check(&mut documents, &refused, &mut found.problems);
    let (definitions, scenes, mut found) = convert(&documents, found);
    if problems.is_empty() && found.problems.list.is_empty() {
        check_whole(&definitions, &documents, &mut found);
    }

    more |= found.problems.more || found.notes.more;
    problems.append(&mut found.problems.list);
    notes.append(&mut found.notes.list);
    for list in [&mut problems, &mut notes] {
        list.sort_by(|a, b| (&a.source, a.document).cmp(&(&b.source, b.document)));
    }
    Load {
        game: problems.is_empty().then_some(Game {
            definitions,
            scenes,
            documents,
        }),
        problems,
        notes,
        more,
    }
}

/// Asks the engine about everything together. The checks before this should find all that it can say,
/// with a better place. This makes sure that nothing is left out if they don't.
fn check_whole(definitions: &Definitions, documents: &[Document], found: &mut Found) {
    let wrong = match Content::new(definitions.clone()) {
        Ok(content) => content.warnings().to_vec(),
        Err(wrong) => vec![wrong],
    };
    for wrong in wrong {
        let runs = [
            Kind::Curve,
            Kind::GameplayAbility,
            Kind::GameplayController,
            Kind::GameplayEffect,
            Kind::Scene,
        ];
        // What a scene adds starts with the name of the scene.
        let mut owners = documents.iter().filter(|d| runs.contains(&d.kind));
        let owner = owners.find(|d| {
            let name = d.name().unwrap_or_default();
            let rest = wrong.name.strip_prefix(name);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('#'))
        });
        let message = format!("Kepler can't run this: {wrong}");
        match owner {
            Some(owner) => owner.tell(&mut found.problems, "", "unsupported", message),
            None => {
                found.problems.source.clear();
                found.problems.document = 0;
                found.problems.add("", "unsupported", message);
            }
        }
    }
}
