use std::collections::BTreeMap;

use kepler_math::Pcg32;
use kepler_script::{Capture, ExecutionHost, Side, TaskHost};

pub const DAMAGE: &str = "ExecCalc_ArmorPenetration";
pub const THRESHOLD: &str = "WaitForHealthThreshold";

/// What the UGAS runtime will be: attributes, tags and a random stream.
#[derive(Clone, Debug)]
pub struct Game {
    pub source: BTreeMap<String, f64>,
    /// Also the owner of a task.
    pub target: BTreeMap<String, f64>,
    pub tags: Vec<String>,
    pub random: Pcg32,
}

impl Game {
    #[must_use]
    pub fn new(source: &[(&str, f64)], target: &[(&str, f64)]) -> Self {
        let map = |list: &[(&str, f64)]| list.iter().map(|&(n, v)| (n.into(), v)).collect();
        Self {
            source: map(source),
            target: map(target),
            tags: vec![],
            random: Pcg32::new(42, 0),
        }
    }

    #[must_use]
    pub fn x(value: f64) -> Self {
        Self::new(&[("X", value)], &[("Health", 100.0), ("Mana", 8.0)])
    }
}

impl ExecutionHost for Game {
    fn capture(&self, capture: &Capture) -> Option<f64> {
        let side = match capture.side {
            Side::Source => &self.source,
            Side::Target => &self.target,
        };
        side.get(&capture.attribute).copied()
    }
    fn random(&mut self) -> &mut Pcg32 {
        &mut self.random
    }
}

impl TaskHost for Game {
    fn attribute(&self, name: &str) -> Option<f64> {
        self.target.get(name).copied()
    }
    fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }
}

/// What the damage formula needs, by chance.
pub fn fight(random: &mut Pcg32) -> Game {
    let mut any = |most: f64| f64::from(random.next_f32()) * most;
    let source = [
        ("AttackPower", any(500.0)),
        ("ArmorPenetrationFlat", any(80.0)),
        ("ArmorPenetrationPercent", any(1.0)),
        ("CriticalChance", any(1.0)),
        ("CriticalDamage", any(3.0)),
    ];
    let target = [("Armor", any(300.0)), ("DamageReduction", any(1.0))];
    Game::new(&source, &target)
}
