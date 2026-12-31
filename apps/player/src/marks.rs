//! The gate of the markers: every clip of every character, played at the game's speed, and how far
//! each marker misses its constraint. The tests run it on arena's characters, and `--marks`, which
//! `cargo xtask anim` runs, prints it for any model.

use crate::figure::{Character, Characters};
use kepler_anim::{Kind, Play};
use kepler_arena::{BODY, DOCUMENTS, WALK_SPEED};
use std::fmt::Write;

/// One marker of one clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub character: &'static str,
    pub clip: String,
    pub marker: String,
    pub kind: Kind,
    /// In [`Kind::unit`]s, after the IK of the picture.
    pub by: f32,
    /// The same without the IK: what the clip itself does.
    pub without_ik: f32,
    /// Seconds of the clip in each second of the game.
    pub rate: f32,
    /// How fast the character goes over the floor, in metres in a second.
    pub speed: f32,
    /// For a walk or a run, how far it missed at rate 1 and without the IK, as the picture played
    /// it before the rate followed the speed.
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

/// Each marker of each clip of both characters. The walk and the run play at the speed where the
/// game shows them fastest and slowest, and at the rate of [`Character::rate`]: the run at the
/// speed of [`speeds`], and the walk up to [`Character::run_from`]. The others stand still at rate
/// 1.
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
    let from = character.run_from(scale);
    // Each clip that goes, and the speed at which to measure it.
    let mut goes = vec![];
    let roles = character.roles;
    if let Some(run) = roles.run.filter(|&run| character.clips.has(run)) {
        goes.push((run, from.map_or(speed, |f| f.max(speed))));
    }
    if let Some(walk) = roles.walk {
        goes.push((walk, from.map_or(speed, |f| f.min(speed))));
    }
    let mut rows = vec![];
    for (clip, c) in model.clips.iter().enumerate() {
        let gait = goes
            .iter()
            .find(|(doing, _)| character.clips.get(*doing) == Some(clip));
        let play = Play {
            rate: gait.map_or(1.0, |&(doing, speed)| character.rate(doing, speed, scale)),
            speed: gait.map_or(0.0, |&(_, speed)| speed),
            scale,
            targets: &[],
            ik: true,
        };
        let raw = Play {
            ik: false,
            ..play.clone()
        };
        let before = gait.is_some().then(|| {
            model.measure(
                clip,
                &Play {
                    rate: 1.0,
                    ..raw.clone()
                },
            )
        });
        let without = model.measure(clip, &raw);
        for (i, miss) in model.measure(clip, &play).into_iter().enumerate() {
            rows.push(Row {
                character: name,
                clip: c.name.clone(),
                marker: miss.marker,
                kind: miss.kind,
                by: miss.by,
                without_ik: without[i].by,
                rate: play.rate,
                speed: play.speed,
                at_rate_one: before.as_ref().map(|b| b[i].by),
            });
        }
    }
    rows
}

/// The rows as a table to read, a line for each.
pub fn table(rows: &[Row]) -> String {
    let mut out = format!(
        "{:<8} {:<10} {:<14} {:<8} {:>6} {:>6} {:>9} {:>9} {:>9} {:>11}\n",
        "who", "clip", "marker", "kind", "m/s", "rate", "miss", "limit", "no IK", "at rate 1"
    );
    for row in rows {
        let unit = row.kind.unit();
        let before = row
            .at_rate_one
            .map_or(String::new(), |b| format!("{b:.3} {unit}"));
        let over = if row.is_within_limit() { "" } else { "  OVER" };
        let _ = writeln!(
            out,
            "{:<8} {:<10} {:<14} {:<8} {:>6.2} {:>6.2} {:>9} {:>9} {:>9} {:>11}{over}",
            row.character,
            row.clip,
            row.marker,
            row.kind.name(),
            row.speed,
            row.rate,
            format!("{:.3} {unit}", row.by),
            format!("{:.3} {unit}", row.kind.limit()),
            format!("{:.3} {unit}", row.without_ik),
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

    /// What is wrong with `rows`: a marker over its limit that `known` doesn't list, one that
    /// `known` lists over its ceiling, and one that `known` lists but is within its limit now.
    fn misses(rows: &[Row], known: &[(&str, &str, &str, f32)]) -> Vec<String> {
        let mut wrong = vec![];
        let listed = |r: &Row| {
            known
                .iter()
                .find(|k| (k.0, k.1, k.2) == (r.character, r.clip.as_str(), r.marker.as_str()))
        };
        for row in rows {
            let name = format!("{} {} {}", row.character, row.clip, row.marker);
            match listed(row) {
                None if !row.is_within_limit() => wrong.push(format!("{name}: over its limit")),
                Some(k) if row.by > k.3 => {
                    wrong.push(format!("{name}: {} over its ceiling of {}", row.by, k.3));
                }
                Some(_) if row.is_within_limit() => {
                    wrong.push(format!("{name}: within its limit, so no longer known over"));
                }
                _ => {}
            }
        }
        for k in known {
            let found = rows.iter().any(|r| listed(r) == Some(k));
            if !found {
                wrong.push(format!("{} {} {}: not measured", k.0, k.1, k.2));
            }
        }
        wrong
    }

    #[test]
    fn every_marker_of_arenas_clips_is_within_its_limit() {
        let rows = rows(&Characters::arena());
        // None is known to be over its limit.
        let wrong = misses(&rows, &[]);
        assert!(wrong.is_empty(), "{wrong:#?}\n{}", table(&rows));
        // Both feet of each character's walk and run are planted, toes and ankles, so the gate
        // sees them.
        for who in ["hero", "goblin"] {
            for clip in ["walk", "run"] {
                let feet = rows.iter().filter(|r| r.character == who && r.clip == clip);
                assert_eq!(feet.count(), 4, "{who} {clip}\n{}", table(&rows));
            }
        }
    }

    /// The IK holds the feet: no marker misses by more with it, and some that were over their
    /// limit without it are within it now. The hero's left toes rose 3 cm while they slid 4.5 cm
    /// in a planted window of the walk. The goblin falls with its hips held on the ragdoll's
    /// pelvis, so its left toes dragged 7 cm.
    #[test]
    fn the_ik_brings_the_feet_within_their_limit() {
        let rows = rows(&Characters::arena());
        for row in &rows {
            assert!(row.by <= row.without_ik + 1e-3, "{row:?}");
        }
        for (who, clip, marker) in [("hero", "walk", "LeftToes"), ("goblin", "down", "LeftToes")] {
            let row = rows
                .iter()
                .find(|r| (r.character, r.clip.as_str(), r.marker.as_str()) == (who, clip, marker))
                .unwrap();
            assert!(row.without_ik > Kind::Planted.limit(), "{row:?}");
            assert!(row.is_within_limit(), "{row:?}");
        }
        // Most of the feet are held within a centimetre. The rest are where the leg is straight
        // and can't reach further.
        let held = rows.iter().filter(|r| r.by < 0.01).count();
        assert!(
            held * 10 >= rows.len() * 9,
            "{held} of {}\n{}",
            rows.len(),
            table(&rows)
        );
    }

    /// The hero's run ended 1/60 s short of where it started, so its right foot jumped 6 to 7 cm
    /// at the seam, in the middle of a step. Each loop now ends where it starts.
    #[test]
    fn the_loops_of_arena_have_no_pop_at_their_seam() {
        let characters = Characters::arena();
        for (who, character) in [("hero", &characters.hero), ("goblin", &characters.goblin)] {
            let model = &character.model;
            let scale = character.scale(&BODY);
            for (clip, c) in model.clips.iter().enumerate() {
                if !model.loops(clip) {
                    continue;
                }
                for marker in &c.markers {
                    let at = |s| {
                        model.globals(&model.pose(Some(clip), s))[marker.bone].point(marker.offset)
                    };
                    let pop = (at(c.seconds) - at(0.0)).length() * scale;
                    assert!(pop < 1e-3, "{who} {} {}: {pop} m", c.name, marker.name);
                }
            }
        }
        let rows = rows(&characters);
        let run = rows
            .iter()
            .filter(|r| r.character == "hero" && r.clip == "run" && r.marker.starts_with("Right"));
        for row in run {
            assert!(row.is_within_limit(), "{row:?}");
        }
    }

    #[test]
    fn a_known_marker_over_its_ceiling_fails() {
        let row = |marker: &str, by| Row {
            character: "hero",
            clip: "walk".into(),
            marker: marker.into(),
            kind: Kind::Planted,
            by,
            without_ik: by,
            rate: 1.0,
            speed: 1.0,
            at_rate_one: None,
        };
        let known = [("hero", "walk", "LeftToes", 0.06)];
        assert!(misses(&[row("LeftToes", 0.055)], &known).is_empty());
        assert_eq!(
            misses(&[row("LeftToes", 0.07)], &known),
            ["hero walk LeftToes: 0.07 over its ceiling of 0.06"]
        );
        assert_eq!(
            misses(&[row("LeftToes", 0.01)], &known),
            ["hero walk LeftToes: within its limit, so no longer known over"]
        );
        assert_eq!(
            misses(&[row("LeftToes", 0.055), row("LeftFoot", 0.051)], &known),
            ["hero walk LeftFoot: over its limit"]
        );
        assert_eq!(misses(&[], &known), ["hero walk LeftToes: not measured"]);
    }

    /// The walk of demo 2 played at rate 1, so its feet slid metres. Even at the speed where the
    /// run takes over they slide.
    #[test]
    fn at_rate_one_the_walks_slide_over_the_limit() {
        let rows = rows(&Characters::arena());
        let walks: Vec<_> = rows.iter().filter(|r| r.clip == "walk").collect();
        assert!(!walks.is_empty());
        for row in walks {
            let before = row.at_rate_one.unwrap();
            assert!(before > 4.0 * Kind::Planted.limit(), "{row:?}");
        }
    }

    /// The runs are made for about arena's speeds, so their legs don't race. The walks played
    /// 7.5 and 16 times as fast there.
    #[test]
    fn the_runs_play_near_rate_one_at_arenas_speeds() {
        let rows = rows(&Characters::arena());
        for (who, speed) in speeds() {
            let run: Vec<_> = rows
                .iter()
                .filter(|r| r.character == who && r.clip == "run")
                .collect();
            assert!(!run.is_empty(), "{who}");
            for row in run {
                assert_eq!(row.speed, speed, "{row:?}");
                assert!((0.7..1.5).contains(&row.rate), "{row:?}");
            }
        }
    }
}
