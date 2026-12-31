//! The duel sample, without a picture or a window: two fighters on a line who walk, jump, strike
//! light or heavy, and block, for rounds. Peers play it through `kepler-rollback`: [`Duel`] is a
//! [`Pads`] game, and each player gives a [`Pad`] each tick.
//!
//! ```
//! use kepler_duel::{Duel, Pad, Rules};
//! use kepler_replay::Game;
//! use kepler_rollback::Pads;
//!
//! let mut duel = Duel::new(Rules::default());
//! let right = Pad { right: true, ..Pad::default() };
//! for _ in 0..60 {
//!     duel.pads(&[right, Pad::default()]);
//!     duel.tick()?;
//! }
//! assert!(duel.state().fighters[0].x > -800);
//! # Ok::<(), kepler_ecs::Error>(())
//! ```
//!
//! # The order of a tick
//!
//! 1. **Rounds**: between two rounds nobody moves. When the pause ends, the next round starts.
//! 2. **Pads**: each fighter, player 0 first, does what its pad holds, unless an attack or a hit
//!    holds it. Block stands still. An attack starts only on the ground.
//! 3. **Movement**: jumps rise and fall, fighters stay inside the stage and don't pass through each
//!    other, and each turns to face the other.
//! 4. **Hits**: each attack in its active frames hits once if the other is in reach. Both hit at
//!    once, so the order of the players changes nothing.
//! 5. **Knock-outs**: who has no health left loses the round. A double knock-out scores for nobody.
//!
//! All state is integers: positions in thousandths of a metre, times in ticks of 1/60 s.

use kepler_ecs::{Resource, World};
use kepler_replay::Game;
use kepler_rollback::Pads;
use serde::{Deserialize, Serialize};

/// The rules in `entities/duel_rules.json`, as the program carries them.
pub const RULES: &str = include_str!("../entities/duel_rules.json");

/// What one player holds in one tick. Every field is written, as the world keeps the pads of the
/// next tick and a snapshot must be complete.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pad {
    pub left: bool,
    pub right: bool,
    pub jump: bool,
    pub light: bool,
    pub heavy: bool,
    pub block: bool,
}

/// The frames, reach and damage of one attack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attack {
    /// Ticks before it can hit.
    pub startup: u32,
    /// Ticks it can hit in.
    pub active: u32,
    /// Ticks after, in which the attacker can't act.
    pub recovery: u32,
    /// How far in front it hits, from the attacker's centre.
    pub reach: i32,
    pub damage: i32,
    /// Ticks the one it hits can't act.
    pub stun: u32,
}

impl Attack {
    const fn total(&self) -> u32 {
        self.startup + self.active + self.recovery
    }
}

/// The numbers of the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub health: i32,
    pub rounds_to_win: u32,
    /// Ticks between a knock-out and the next round.
    pub round_pause: u32,
    /// The stage goes from `-half_width` to `half_width`.
    pub half_width: i32,
    /// How far apart the fighters start.
    pub start_gap: i32,
    /// How close two fighters can come.
    pub body: i32,
    /// Per tick.
    pub walk_speed: i32,
    /// Upwards, per tick, at the start of a jump.
    pub jump_speed: i32,
    /// Taken from the upward speed each tick.
    pub gravity: i32,
    /// A blocked hit takes the damage divided by this.
    pub chip_divisor: i32,
    pub light: Attack,
    pub heavy: Attack,
}

impl Rules {
    /// Reads rules from JSON.
    ///
    /// # Errors
    /// If the text isn't such rules, or a number would break the game, such as a divisor of 0.
    pub fn from_json(text: &str) -> Result<Rules, String> {
        let rules: Rules = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if rules.chip_divisor <= 0 || rules.health <= 0 || rules.rounds_to_win == 0 {
            return Err("health, rounds_to_win and chip_divisor must be above 0".into());
        }
        // Both bodies must fit on the stage, or movement has no place to put them.
        if rules.body <= 0 || rules.half_width < rules.body {
            return Err("body must be above 0, and half_width at least body".into());
        }
        Ok(rules)
    }
}

impl Default for Rules {
    /// Those in `entities/duel_rules.json`.
    fn default() -> Self {
        Rules::from_json(RULES).expect("the rules of the sample are valid")
    }
}

/// Which attack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Strike {
    Light,
    Heavy,
}

/// What a fighter does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    #[default]
    Idle,
    Walk,
    Block,
    /// An attack, `frame` ticks after it started. `landed` once it hit.
    Attack {
        strike: Strike,
        frame: u32,
        landed: bool,
    },
    /// Hit, for `left` more ticks.
    Stunned {
        left: u32,
    },
}

/// One fighter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fighter {
    pub x: i32,
    /// Above the ground.
    pub y: i32,
    pub vy: i32,
    /// 1 faces right, -1 left.
    pub facing: i32,
    pub health: i32,
    pub action: Action,
    /// Rounds won.
    pub wins: u32,
}

/// The whole state of a duel, in the world.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub fighters: [Fighter; 2],
    /// From 1.
    pub round: u32,
    /// Ticks left before the next round starts, after a knock-out.
    pub pause: u32,
    /// Who won each round so far, `None` for a double knock-out.
    pub rounds: Vec<Option<usize>>,
    /// Who won the match, once somebody has.
    pub winner: Option<usize>,
    pub tick: u64,
}

impl State {
    /// Whether the round is on: nobody won the match and no pause runs.
    #[must_use]
    pub fn playing(&self) -> bool {
        self.winner.is_none() && self.pause == 0
    }
}

impl Resource for State {
    const NAME: &str = "duel.state";
}

/// The pads of the next tick. In the world, so a snapshot holds them.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Held([Pad; 2]);

impl Resource for Held {
    const NAME: &str = "duel.held";
}

/// A running duel.
pub struct Duel {
    rules: Rules,
    world: World,
}

impl Duel {
    #[must_use]
    pub fn new(rules: Rules) -> Self {
        let mut world = World::new();
        let fighter = |x: i32, facing| Fighter {
            x,
            y: 0,
            vy: 0,
            facing,
            health: rules.health,
            action: Action::Idle,
            wins: 0,
        };
        let half = rules.start_gap / 2;
        world.set_resource(State {
            fighters: [fighter(-half, 1), fighter(half, -1)],
            round: 1,
            pause: 0,
            rounds: vec![],
            winner: None,
            tick: 0,
        });
        world.set_resource(Held::default());
        Duel { rules, world }
    }

    #[must_use]
    pub fn rules(&self) -> &Rules {
        &self.rules
    }

    /// A copy of the state.
    #[must_use]
    pub fn state(&self) -> State {
        self.world.resource::<State>().clone()
    }
}

fn start_round(rules: &Rules, state: &mut State) {
    let half = rules.start_gap / 2;
    for (i, f) in state.fighters.iter_mut().enumerate() {
        f.x = if i == 0 { -half } else { half };
        f.y = 0;
        f.vy = 0;
        f.facing = if i == 0 { 1 } else { -1 };
        f.health = rules.health;
        f.action = Action::Idle;
    }
    state.round += 1;
}

fn attack_of(rules: &Rules, strike: Strike) -> &Attack {
    match strike {
        Strike::Light => &rules.light,
        Strike::Heavy => &rules.heavy,
    }
}

/// What the pad makes of a fighter that is free to act, and how far it walks.
fn act(rules: &Rules, f: &mut Fighter, pad: Pad) {
    let grounded = f.y == 0;
    match f.action {
        Action::Stunned { left } => {
            f.action = if left > 1 {
                Action::Stunned { left: left - 1 }
            } else {
                Action::Idle
            };
            return;
        }
        Action::Attack {
            strike,
            frame,
            landed,
        } => {
            let frame = frame + 1;
            if frame < attack_of(rules, strike).total() {
                f.action = Action::Attack {
                    strike,
                    frame,
                    landed,
                };
                return;
            }
            // The attack is over: this tick the pad acts again.
            f.action = Action::Idle;
        }
        Action::Idle | Action::Walk | Action::Block => {}
    }
    if grounded && pad.block {
        f.action = Action::Block;
        return;
    }
    if grounded && (pad.light || pad.heavy) {
        // Heavy wins when both are held.
        let strike = if pad.heavy {
            Strike::Heavy
        } else {
            Strike::Light
        };
        f.action = Action::Attack {
            strike,
            frame: 0,
            landed: false,
        };
        return;
    }
    let way = i32::from(pad.right) - i32::from(pad.left);
    f.x += way * rules.walk_speed;
    f.action = if way == 0 { Action::Idle } else { Action::Walk };
    if grounded && pad.jump {
        f.vy = rules.jump_speed;
    }
}

fn movement(rules: &Rules, state: &mut State) {
    for f in &mut state.fighters {
        if f.y > 0 || f.vy > 0 {
            f.y += f.vy;
            f.vy -= rules.gravity;
            if f.y <= 0 {
                f.y = 0;
                f.vy = 0;
            }
        }
        let edge = rules.half_width - rules.body / 2;
        f.x = f.x.clamp(-edge, edge);
    }
    let [a, b] = &mut state.fighters;
    // Bodies only push on the ground: a jump goes over.
    if a.y == 0 && b.y == 0 && (b.x - a.x).abs() < rules.body {
        let middle = (a.x + b.x).div_euclid(2);
        let (left, right) = if a.x <= b.x { (a, b) } else { (b, a) };
        let edge = rules.half_width - rules.body / 2;
        let mut l = middle - rules.body / 2;
        let mut r = l + rules.body;
        if l < -edge {
            l = -edge;
            r = l + rules.body;
        }
        if r > edge {
            r = edge;
            l = r - rules.body;
        }
        left.x = l;
        right.x = r;
    }
    let [a, b] = &mut state.fighters;
    if a.x != b.x {
        a.facing = if b.x > a.x { 1 } else { -1 };
        b.facing = -a.facing;
    }
}

/// The damage and stun that `attacker` gives `defender` this tick, if it hits.
fn hit(rules: &Rules, attacker: &Fighter, defender: &Fighter) -> Option<(i32, u32)> {
    let Action::Attack {
        strike,
        frame,
        landed: false,
    } = attacker.action
    else {
        return None;
    };
    let attack = attack_of(rules, strike);
    if frame < attack.startup || frame >= attack.startup + attack.active {
        return None;
    }
    let ahead = (defender.x - attacker.x) * attacker.facing;
    if ahead < 0 || ahead > attack.reach || (defender.y - attacker.y).abs() > rules.body * 2 {
        return None;
    }
    // A block holds against a hit from the front, and only on the ground.
    let blocked = defender.action == Action::Block && defender.facing == -attacker.facing;
    if blocked {
        Some((attack.damage / rules.chip_divisor, 0))
    } else {
        Some((attack.damage, attack.stun))
    }
}

fn hits(rules: &Rules, state: &mut State) {
    let [a, b] = state.fighters;
    let both = [hit(rules, &a, &b), hit(rules, &b, &a)];
    for (attacker, landed) in both.iter().enumerate() {
        let Some((damage, stun)) = *landed else {
            continue;
        };
        if let Action::Attack { landed, .. } = &mut state.fighters[attacker].action {
            *landed = true;
        }
        let defender = &mut state.fighters[1 - attacker];
        defender.health = (defender.health - damage).max(0);
        if stun > 0 {
            defender.action = Action::Stunned { left: stun };
            defender.vy = defender.vy.min(0);
        }
    }
}

fn knock_outs(rules: &Rules, state: &mut State) {
    let down = state.fighters.map(|f| f.health == 0);
    let winner = match down {
        [false, false] => return,
        [true, true] => None,
        [false, true] => Some(0),
        [true, false] => Some(1),
    };
    state.rounds.push(winner);
    if let Some(w) = winner {
        state.fighters[w].wins += 1;
        if state.fighters[w].wins >= rules.rounds_to_win {
            state.winner = Some(w);
            return;
        }
    }
    state.pause = rules.round_pause;
    if state.pause == 0 {
        // No pause: the next round starts now, or the same knock-out would score again.
        start_round(rules, state);
    }
}

/// One tick of the rules, on its own so that a test can run it on a state.
pub fn step(rules: &Rules, state: &mut State, pads: [Pad; 2]) {
    state.tick += 1;
    if state.winner.is_some() {
        return;
    }
    if state.pause > 0 {
        state.pause -= 1;
        if state.pause == 0 {
            start_round(rules, state);
        }
        return;
    }
    for (f, pad) in state.fighters.iter_mut().zip(pads) {
        act(rules, f, pad);
    }
    movement(rules, state);
    hits(rules, state);
    knock_outs(rules, state);
}

impl Game for Duel {
    const NAME: &'static str = "duel";
    type Input = [Pad; 2];
    type Error = String;

    fn input(&mut self, pads: &[Pad; 2]) -> Result<(), String> {
        self.world.resource_mut::<Held>().0 = *pads;
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        let pads = self.world.resource::<Held>().0;
        let mut state = self.world.resource_mut::<State>();
        step(&self.rules, &mut state, pads);
        Ok(())
    }

    fn world(&self) -> &World {
        &self.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

impl Pads for Duel {
    type Pad = Pad;

    fn pads(&mut self, pads: &[Pad]) {
        let mut held = self.world.resource_mut::<Held>();
        for (slot, pad) in held.0.iter_mut().zip(pads) {
            *slot = *pad;
        }
    }
}

pub mod playtest;
