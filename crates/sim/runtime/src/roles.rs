//! Who may send which actions: the project's roles, given to players in the order they join.

use std::collections::{BTreeMap, BTreeSet};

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
/// [`Actions::player`], or the number of one who left. A server's `Rules` is a closure that calls
/// [`Seats::allows`].
#[derive(Clone, Debug)]
pub struct Seats {
    roles: Vec<Role>,
    /// The role of each player, `None` for one who watches.
    players: Vec<Option<usize>>,
    /// The players that left. The next to join take their numbers, the smallest first.
    left: BTreeSet<u32>,
}

impl Seats {
    #[must_use]
    pub fn new(project: &Project) -> Self {
        let documents = &project.game.documents;
        let roles = project
            .roles
            .iter()
            .map(|role| Role {
                name: role.name.clone(),
                seats: role.seats,
                people: role.people,
                agents: role.agents,
                actions: actions_of(documents, role),
                held: 0,
            })
            .collect();
        Self {
            roles,
            players: Vec::new(),
            left: BTreeSet::new(),
        }
    }

    /// Gives the next player the first role that takes them and still has a seat. Returns the
    /// player and the role's name, `None` if they watch. From the [`MAX_PLAYERS`]th player on,
    /// everyone watches: the runtime takes no input from them.
    pub fn join(&mut self, taker: Taker) -> (u32, Option<&str>) {
        let player = self.next();
        let found = (0..self.roles.len()).find(|index| self.takes(player, *index, taker));
        self.sit(player, found);
        (player, self.role(player))
    }

    /// Gives the next player the role named `role`. Returns the player. `None`, and nothing
    /// changes, if there is no such role, or it doesn't take them or has no seat left.
    pub fn join_as(&mut self, taker: Taker, role: &str) -> Option<u32> {
        let player = self.next();
        let found = self.roles.iter().position(|known| known.name == role)?;
        if !self.takes(player, found, taker) {
            return None;
        }
        self.sit(player, Some(found));
        Some(player)
    }

    /// Takes back the seat of a player who left. The next to join gets their number.
    pub fn leave(&mut self, player: u32) {
        let index = usize::try_from(player).ok();
        let Some(seat) = index.and_then(|index| self.players.get_mut(index)) else {
            return;
        };
        if let Some(role) = seat.take() {
            self.roles[role].held -= 1;
        }
        self.left.insert(player);
    }

    /// The number of the next player.
    fn next(&self) -> u32 {
        let new = || u32::try_from(self.players.len()).unwrap_or(u32::MAX);
        self.left.first().copied().unwrap_or_else(new)
    }

    fn takes(&self, player: u32, role: usize, taker: Taker) -> bool {
        let role = &self.roles[role];
        let takes = match taker {
            Taker::Person => role.people,
            Taker::Agent => role.agents,
        };
        player < MAX_PLAYERS && takes && role.seats.is_none_or(|seats| role.held < seats)
    }

    /// Gives `player`, who is the [`next`](Self::next), this role.
    fn sit(&mut self, player: u32, role: Option<usize>) {
        if let Some(role) = role {
            self.roles[role].held += 1;
        }
        self.left.remove(&player);
        let index = usize::try_from(player).unwrap_or(usize::MAX);
        match self.players.get_mut(index) {
            Some(seat) => *seat = role,
            None => self.players.push(role),
        }
    }

    /// The role of a player, `None` if they watch left or never joined.
    #[must_use]
    pub fn role(&self, player: u32) -> Option<&str> {
        let index = (*self.players.get(usize::try_from(player).ok()?)?)?;
        Some(&self.roles[index].name)
    }

    /// What `player` plays as, `None` if they watch, left or never joined: their role, or `""`
    /// in a project without roles, where everybody who joined plays. No role has an empty name.
    /// What a server, a host and peers tell a player about their seat.
    #[must_use]
    pub fn plays(&self, player: u32) -> Option<&str> {
        if !self.roles.is_empty() {
            return self.role(player);
        }
        let joined = usize::try_from(player).is_ok_and(|player| player < self.players.len());
        (joined && player < MAX_PLAYERS && !self.left.contains(&player)).then_some("")
    }

    /// Whether `player` may send `input`: only for themselves, and only actions of their role.
    /// Any action in a project without roles.
    #[must_use]
    pub fn allows(&self, player: u32, input: &Actions) -> bool {
        if input.player != player {
            return false;
        }
        if self.roles.is_empty() {
            return self.plays(player).is_some();
        }
        let role = usize::try_from(player)
            .ok()
            .and_then(|p| self.players.get(p).copied().flatten());
        may_send(role.map(|index| &self.roles[index].actions), &input.values)
    }
}

/// The actions that a role may send: its own and those of its sets.
pub(crate) fn actions_of(
    documents: &[kepler_content::Document],
    role: &kepler_project::Role,
) -> BTreeSet<String> {
    let mut actions: BTreeSet<String> = role.actions.iter().cloned().collect();
    for set in &role.sets {
        actions.extend(set_actions(documents, set).into_iter().map(str::to_owned));
    }
    actions
}

/// Whether a player whose role may send `actions` may send `values`: nothing for one without a
/// role. The one rule of a server, through [`Seats::allows`], and of peers, through the runtime's
/// pads.
pub(crate) fn may_send(actions: Option<&BTreeSet<String>>, values: &BTreeMap<String, f64>) -> bool {
    actions.is_some_and(|actions| values.keys().all(|name| actions.contains(name)))
}
