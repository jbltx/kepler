//! What the hub needs from a real machine and a real project.

use std::{
    fs,
    io::ErrorKind,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{Config, Host, private::secret};

/// Where the owner of a project says who may join. No agent can write there through the hub.
pub const CONFIG: &str = ".kepler/hub.json";

const EXAMPLE: &str =
    r#"{ "members": [{ "agent": "ada", "roles": ["author"], "writes": ["**"] }] }"#;

pub(crate) struct Machine;

impl Host for Machine {
    fn now(&mut self) -> u64 {
        let time = SystemTime::now().duration_since(UNIX_EPOCH);
        time.map_or(0, |time| {
            u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
        })
    }

    fn id(&mut self) -> String {
        // The hub refuses an empty id, so without randomness it opens no session.
        secret().unwrap_or_default()
    }
}

impl Config {
    /// Reads `.kepler/hub.json`.
    ///
    /// # Errors
    /// If it isn't there or isn't right. The message says what to do.
    pub fn read(project: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(project.join(CONFIG)).map_err(|e| match e.kind() {
            ErrorKind::NotFound => format!(
                "{} has no {CONFIG}. The owner says there who may join, for example: {EXAMPLE}",
                project.display()
            ),
            _ => format!("{CONFIG}: {e}"),
        })?;
        let config: Self = serde_json::from_str(&text).map_err(|e| format!("{CONFIG}: {e}"))?;
        if config.lease < 10 {
            return Err(format!("{CONFIG}: a lease has at least 10 seconds"));
        }
        Ok(config)
    }
}

#[cfg(test)]
#[test]
fn the_example_is_right() {
    let config: Config = serde_json::from_str(EXAMPLE).unwrap();
    assert_eq!((config.members.len(), config.lease), (1, 600));
}
