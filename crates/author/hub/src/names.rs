//! Array elements named by their `name`, as in `playtests/lava.json#/steps/burnt`.
//!
//! The hub turns each such key into an index before it does anything else with a path. So conflicts,
//! claims and the log only see indices, and two agents who mean the same step by its name and by its
//! index still run into each other.

use std::collections::BTreeMap;

use kepler_protocol::{
    NonEmpty, Path, Revision, SessionId, WorkspaceId,
    edit::{Change, Edit},
    hub::{Code, Refusal},
    path::BadPath,
};
use serde_json::Value;

use crate::{Hub, data, refuse, versions::Known, workspace::Workspace};

/// The same path with an index for each name. A document that isn't there, or a value that isn't,
/// ends the search: the rest stays as it is, for whatever comes next to refuse or create.
pub(crate) fn resolve(document: Option<&Value>, path: &Path) -> Result<Path, Refusal> {
    let Some(mut value) = document else {
        return Ok(path.clone());
    };
    let Some(keys) = path.pointer().strip_prefix('/') else {
        return Ok(path.clone());
    };
    let mut pointer = String::new();
    let mut keys = keys.split('/');
    for key in keys.by_ref() {
        let next = match value {
            Value::Array(items) if !is_index(key) => {
                let name = key.replace("~1", "/").replace("~0", "~");
                let named =
                    |(_, item): &(usize, &Value)| item.get("name") == Some(&name.as_str().into());
                let mut found = items.iter().enumerate().filter(named);
                match (found.next(), found.next()) {
                    (Some((i, item)), None) => {
                        pointer = format!("{pointer}/{i}");
                        value = item;
                        continue;
                    }
                    (None, _) => {
                        format!("no element of {}#{pointer} is named {name:?}", path.doc())
                    }
                    (Some(_), Some(_)) => format!(
                        "two elements of {}#{pointer} are named {name:?}. Use the index",
                        path.doc()
                    ),
                }
            }
            Value::Array(items) => {
                pointer = format!("{pointer}/{key}");
                match key.parse::<usize>().ok().and_then(|i| items.get(i)) {
                    Some(item) => {
                        value = item;
                        continue;
                    }
                    None => break,
                }
            }
            Value::Object(map) => {
                pointer = format!("{pointer}/{key}");
                let unescaped = key.replace("~1", "/").replace("~0", "~");
                match map.get(&unescaped) {
                    Some(item) => {
                        value = item;
                        continue;
                    }
                    None => break,
                }
            }
            _ => {
                pointer = format!("{pointer}/{key}");
                break;
            }
        };
        return refuse(Code::BadRequest, next);
    }
    for key in keys {
        pointer = format!("{pointer}/{key}");
    }
    let resolved = Path::parse(&format!("{}#{pointer}", path.doc()));
    resolved.or_else(|e| refuse(Code::Internal, e.to_string()))
}

/// An index, or `-` for the end. JSON pointers have no leading zeros.
fn is_index(key: &str) -> bool {
    let digits = !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit());
    key == "-" || digits && (key == "0" || !key.starts_with('0'))
}

impl Hub {
    /// The same edit with an index for each name, as the author saw the documents: at the edit's
    /// base, or in its workspace. Changes apply in order, so each one finds its names with the
    /// earlier ones applied: after an insert at the front, a name still means the same element.
    pub(crate) fn resolve_edit(
        &self,
        id: &SessionId,
        edit: &Edit,
        workspace: Option<&WorkspaceId>,
    ) -> Result<Edit, Refusal> {
        let workspace = workspace.map(|name| self.workspace(id, name)).transpose()?;
        let load = |path: &Path| match workspace {
            Some(workspace) => self.document(path.doc(), Some(workspace)),
            None => self.document_at(path.doc(), edit.base),
        };
        // Each document as the author saw it, and then with the changes so far.
        let mut working: BTreeMap<String, Option<Value>> = BTreeMap::new();
        let document = |working: &mut BTreeMap<_, _>, path: &Path| -> Result<String, Refusal> {
            let doc = path.doc().to_ascii_lowercase();
            if !working.contains_key(&doc) {
                working.insert(doc.clone(), load(path)?);
            }
            Ok(doc)
        };
        let mut resolved = edit.clone();
        for read in &mut resolved.reads {
            let doc = document(&mut working, read)?;
            *read = resolve(working[&doc].as_ref(), read)?;
        }
        let mut changes = resolved.changes.to_vec();
        for change in &mut changes {
            if matches!(change, Change::SetFile { .. } | Change::SetText { .. }) {
                continue;
            }
            let doc = document(&mut working, change.path())?;
            let current = working[&doc].as_ref();
            match change {
                Change::Set { path: at, .. } | Change::Remove { path: at } => {
                    *at = resolve(current, at)?;
                }
                Change::Insert { path: at, .. } => {
                    // Only what comes before the index can be a name.
                    let place = resolve(current, at.path())?.try_into();
                    *at = place.or_else(|e: BadPath| refuse(Code::Internal, e.to_string()))?;
                }
                Change::SetFile { .. } | Change::SetText { .. } => {}
            }
            // A change that doesn't fit is refused later, with its reason.
            if let Some(document) = working.get_mut(&doc) {
                let _ = data::apply(document, change);
            }
        }
        let changes = NonEmpty::new(changes);
        resolved.changes = changes.map_or_else(|| refuse(Code::Internal, "no changes left"), Ok)?;
        Ok(resolved)
    }

    /// The same paths with an index for each name, as the project or a workspace has them now.
    pub(crate) fn resolve_paths(
        &self,
        paths: &[Path],
        workspace: Option<&Workspace>,
    ) -> Result<Vec<Path>, Refusal> {
        let mut seen = BTreeMap::new();
        let mut resolved = Vec::with_capacity(paths.len());
        for path in paths {
            let doc = path.doc().to_ascii_lowercase();
            if !seen.contains_key(&doc) {
                seen.insert(doc.clone(), self.document(path.doc(), workspace)?);
            }
            resolved.push(resolve(seen[&doc].as_ref(), path)?);
        }
        Ok(resolved)
    }

    /// A document as it was at a revision. The newest one if the hub saw it only later.
    fn document_at(&self, doc: &str, revision: Revision) -> Result<Option<Value>, Refusal> {
        let whole = Path::parse(doc).or_else(|e| refuse(Code::Internal, e.to_string()))?;
        match self.state.value(&*self.disk, &whole, revision)? {
            Known::Value(value) => Ok(Some(value)),
            Known::Unseen => self.document(doc, None),
            Known::NoValue | Known::NoDocument => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn resolved(document: &Value, path: &str) -> Result<String, String> {
        let path = Path::parse(path).unwrap();
        let found = resolve(Some(document), &path);
        found
            .map(|path| path.to_string())
            .map_err(|refusal| refusal.message)
    }

    #[test]
    fn a_name_becomes_the_index_of_its_element() {
        let script = json!({ "steps": [
            { "advance": 1 },
            { "name": "burnt", "expect": "a", "attributes": { "x/y": [1, { "name": "deep" }] } },
            { "name": "two", "advance": 1 },
            { "name": "two", "advance": 2 },
            { "name": "a/b~c", "advance": 1 },
        ] });
        let at = |path: &str| resolved(&script, &format!("p.json#{path}"));
        assert_eq!(at("/steps/burnt").unwrap(), "p.json#/steps/1");
        assert_eq!(
            at("/steps/burnt/attributes/x~1y/1/name").unwrap(),
            "p.json#/steps/1/attributes/x~1y/1/name"
        );
        assert_eq!(
            at("/steps/burnt/attributes/x~1y/deep").unwrap(),
            "p.json#/steps/1/attributes/x~1y/1"
        );
        assert_eq!(at("/steps/a~1b~0c").unwrap(), "p.json#/steps/4");
        // What has no name stays as it is.
        for same in [
            "/steps/0",
            "/steps/-",
            "/steps/9/x",
            "/nothing/x",
            "/steps/0/advance/x",
        ] {
            assert_eq!(at(same).unwrap(), format!("p.json#{same}"));
        }
        assert_eq!(resolved(&script, "p.json").unwrap(), "p.json");
        let unknown = at("/steps/walk").unwrap_err();
        assert_eq!(unknown, r#"no element of p.json#/steps is named "walk""#);
        let twice = at("/steps/two/advance").unwrap_err();
        assert!(
            twice.starts_with("two elements of p.json#/steps"),
            "{twice}"
        );
        // A leading zero isn't an index, so it is a name, and nobody has it.
        assert!(at("/steps/01").is_err());
        assert_eq!(
            resolve(None, &Path::parse("p.json#/a/b").unwrap())
                .unwrap()
                .to_string(),
            "p.json#/a/b"
        );
    }
}
