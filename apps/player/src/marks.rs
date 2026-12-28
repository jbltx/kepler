//! The gate of the markers: every clip of every character, played at the game's speed, and how far
//! each marker misses its constraint. The tests run it on arena's characters, and `--marks`, which
//! `cargo xtask anim` runs, prints it for any model.

use crate::figure::{Character, Characters};
use kepler_anim::{Doing, Kind, Play};
use kepler_arena::{BODY, DOCUMENTS, WALK_SPEED};
use std::fmt::Write;

/// One marker of one clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub character: &'static str,
    pub clip: String,
    pub marker: String,
    pub kind: Kind,
    /// In [`Kind::unit`]s.
    pub by: f32,
    /// Seconds of the clip in each second of the game.
    pub rate: f32,
    /// For a walk, how far it missed at rate 1, as the picture played it before the rate followed
    /// the speed.
    pub at_rate_one: Option<f32>,
}

impl Row {
    #[must_use]
    pub fn is_within_limit(&self) -> bool {
        self.by <= self.kind.limit()
    }
}

/// How fast each character walks in arena, in metres in a second: the hero at [`WALK_SPEED`], a
/// goblin at the `ChaseSpeed` of its documents.
pub fn speeds() -> [(&'static str, f32); 2] {
    [("hero", WALK_SPEED), ("goblin", chase_speed())]
}

/// The base value of `ChaseSpeed` in arena's documents. Arena keeps what it reads to itself.
fn chase_speed() -> f32 {
    let text = DOCUMENTS
        .iter()
        .map(|(_, text)| *text)
        .find_map(|text| text.split_once("name: ChaseSpeed").map(|(_, after)| after))
        .expect("arena has a ChaseSpeed");
    let value = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("defaultBaseValue:"))
        .expect("ChaseSpeed has a base value");
    value.trim().parse().expect("ChaseSpeed is a number")
}

/// Each marker of each clip of both characters. The walk plays at the speed of [`speeds`] and the
/// rate of [`Character::walk_rate`], the others standing still at rate 1.
pub fn rows(characters: &Characters) -> Vec<Row> {
    let [(hero, hero_speed), (goblin, goblin_speed)] = speeds();
    let mut rows = vec![];
    for (name, character, speed) in [
        (hero, &characters.hero, hero_speed),
        (goblin, &characters.goblin, goblin_speed),
    ] {
        rows.extend(of(name, character, speed));
    }
    rows
}

fn of(name: &'static str, character: &Character, speed: f32) -> Vec<Row> {
    let model = &character.model;
    let scale = character.scale(&BODY);
    let walk = character.clips.get(Doing::Walking);
    let mut rows = vec![];
    for (clip, c) in model.clips.iter().enumerate() {
        let is_walk = walk == Some(clip);
        let play = Play {
            rate: if is_walk {
                character.walk_rate(speed, scale)
            } else {
                1.0
            },
            speed: if is_walk { speed } else { 0.0 },
            scale,
            targets: &[],
        };
        let before = is_walk.then(|| {
            model.measure(
                clip,
                &Play {
                    rate: 1.0,
                    ..play.clone()
                },
            )
        });
        for (i, miss) in model.measure(clip, &play).into_iter().enumerate() {
            rows.push(Row {
                character: name,
                clip: c.name.clone(),
                marker: miss.marker,
                kind: miss.kind,
                by: miss.by,
                rate: play.rate,
                at_rate_one: before.as_ref().map(|b| b[i].by),
            });
        }
    }
    rows
}

/// The rows as a table to read, a line for each.
pub fn table(rows: &[Row]) -> String {
    let mut out = format!(
        "{:<8} {:<10} {:<14} {:<8} {:>6} {:>9} {:>9} {:>11}\n",
        "who", "clip", "marker", "kind", "rate", "miss", "limit", "at rate 1"
    );
    for row in rows {
        let unit = row.kind.unit();
        let before = row
            .at_rate_one
            .map_or(String::new(), |b| format!("{b:.3} {unit}"));
        let over = if row.is_within_limit() { "" } else { "  OVER" };
        let _ = writeln!(
            out,
            "{:<8} {:<10} {:<14} {:<8} {:>6.2} {:>9} {:>9} {:>11}{over}",
            row.character,
            row.clip,
            row.marker,
            row.kind.name(),
            row.rate,
            format!("{:.3} {unit}", row.by),
            format!("{:.3} {unit}", row.kind.limit()),
            before,
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arena_walks_at_the_speeds_of_its_documents() {
        assert_eq!(speeds(), [("hero", 5.0), ("goblin", 3.0)]);
    }

    /// Over their limit until the IK of #385 pins them. The goblin falls with its hips held on
    /// the ragdoll's pelvis, so its left toes drag 7 cm.
    const KNOWN_OVER: [(&str, &str, &str); 1] = [("goblin", "down", "LeftToes")];

    #[test]
    fn every_marker_of_arenas_clips_is_within_its_limit() {
        let rows = rows(&Characters::arena());
        let over: Vec<_> = rows
            .iter()
            .filter(|r| !r.is_within_limit())
            .map(|r| (r.character, r.clip.as_str(), r.marker.as_str()))
            .collect();
        assert_eq!(over, KNOWN_OVER, "\n{}", table(&rows));
        // Each character's walk has planted feet, so the gate sees it.
        for who in ["hero", "goblin"] {
            let walk = rows
                .iter()
                .filter(|r| r.character == who && r.clip == "walk");
            assert!(walk.count() >= 2, "{who}");
        }
    }

    /// The walk of demo 2 played at rate 1, so its feet slid metres.
    #[test]
    fn at_rate_one_the_walks_slide_over_the_limit() {
        let rows = rows(&Characters::arena());
        let walks: Vec<_> = rows.iter().filter(|r| r.clip == "walk").collect();
        assert!(!walks.is_empty());
        for row in walks {
            let before = row.at_rate_one.unwrap();
            assert!(before > 10.0 * Kind::Planted.limit(), "{row:?}");
        }
    }
}
