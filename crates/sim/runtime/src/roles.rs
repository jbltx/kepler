//! Who may send which actions: the project's roles, given to players in the order they join.

use std::collections::BTreeSet;

use kepler_project::Project;

use crate::{Actions, MAX_PLAYERS, set_actions};

/// Who joins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taker {
    Person,
    Agent,
}

#[derive(Clone, Debug)]
struct Role {
    name: String,
    seats: Option<u32>,
    people: bool,
    agents: bool,
    /// The actions of its sets and its own.
    actions: BTreeSet<String>,
    held: u32,
}

/// The project's roles and who holds them. A player is the index of their join, as in
/// [`Actions::player`]. A server's `Rules` is a closure that calls [`Seats::allows`].
#[derive(Clone, Debug)]
pub struct Seats {
    roles: Vec<Role>,
    /// The role of each player, `None` for one who watches.
    players: Vec<Option<usize>>,
}

impl Seats {
    #[must_use]
    pub fn new(project: &Project) -> Self {
        let documents = &project.game.documents;
        let roles = project
            .roles
            .iter()
            .map(|role| {
                let mut actions: BTreeSet<String> = role.actions.iter().cloned().collect();
                for set in &role.sets {
                    actions.extend(set_actions(documents, set).into_iter().map(str::to_owned));
                }
                Role {
                    name: role.name.clone(),
                    seats: role.seats,
                    people: role.people,
                    agents: role.agents,
                    actions,
                    held: 0,
                }
            })
            .collect();
        Self {
            roles,
            players: Vec::new(),
        }
    }

    /// Gives the next player the first role that takes them and still has a seat. Returns the
    /// player and the role's name, `None` if they watch. From the [`MAX_PLAYERS`]th player on,
    /// everyone watches: the runtime takes no input from them.
    pub fn join(&mut self, taker: Taker) -> (u32, Option<&str>) {
        let player = u32::try_from(self.players.len()).unwrap_or(u32::MAX);
        let plays = player < MAX_PLAYERS;
        let found = self.roles.iter().position(|role| {
            let takes = match taker {
                Taker::Person => role.people,
                Taker::Agent => role.agents,
            };
            plays && takes && role.seats.is_none_or(|seats| role.held < seats)
        });
        self.players.push(found);
        let role = found.map(|i| {
            let role = &mut self.roles[i];
            role.held += 1;
            role.name.as_str()
        });
        (player, role)
    }

    /// The role of a player, `None` if they watch or never joined.
    #[must_use]
    pub fn role(&self, player: u32) -> Option<&str> {
        let index = (*self.players.get(usize::try_from(player).ok()?)?)?;
        Some(&self.roles[index].name)
    }

    /// Whether `player` may send `input`: only for themselves, and only actions of their role.
    #[must_use]
    pub fn allows(&self, player: u32, input: &Actions) -> bool {
        if input.player != player {
            return false;
        }
        let Some(Some(index)) = usize::try_from(player)
            .ok()
            .and_then(|p| self.players.get(p))
        else {
            return false;
        };
        let role = &self.roles[*index];
        input.values.keys().all(|name| role.actions.contains(name))
    }
}
