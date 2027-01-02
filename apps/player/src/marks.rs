//! The gate of the markers: every clip of every model of a project's figure map, played at the
//! speeds where the player shows it, and how far each marker misses its constraint. `--marks`,
//! which `cargo xtask anim` runs, prints it for a project folder.

use crate::figure::Character;
use crate::presented::Models;
use kepler_anim::{Kind, Play};
use kepler_project::{Drawn, Project};
use std::fmt::Write;
use std::path::Path;

/// One marker of one clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The figure: its instance, controller, tag or region.
    pub character: String,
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

/// Each marker of each clip of each figure of the project in `folder`, at the scale of its figure.
///
/// # Errors
/// A project or a model that doesn't load.
pub fn of_project(folder: &Path) -> Result<Vec<Row>, String> {
    let files = kepler_content::Disk;
    let project = crate::project::loaded_in(&files, folder)?;
    let models = Models::load_in(&files, &project, folder)?;
    Ok(rows(&project, &models))
}

/// The rows of each figure of `project`, with its model of `models`. The walk and the run play at
/// the speed where the player changes from one to the other, the fastest walk and the slowest
/// run it shows, and at the rate of [`Character::rate`]. A walk or a run without the other plays at
/// rate 1. The other clips stand still at rate 1.
pub fn rows(project: &Project, models: &Models) -> Vec<Row> {
    let mut rows = vec![];
    for (figure, character) in project.figures.iter().zip(&models.characters) {
        let name = match &figure.draws {
            Drawn::Instance(name)
            | Drawn::Controller(name)
            | Drawn::Tag(name)
            | Drawn::Region(name) => name.clone(),
        };
        rows.extend(of(&name, character, figure.scale));
    }
    rows
}

fn of(name: &str, character: &Character, scale: f32) -> Vec<Row> {
    let model = &character.model;
    let from = character.run_from(scale);
    // The speed at rate 1 of a clip that goes.
    let own = |doing| 1.0 / character.rate(doing, 1.0, scale);
    // Each clip that goes, and the speed at which to measure it.
    let mut goes = vec![];
    let roles = character.roles;
    if let Some(run) = roles.run.filter(|&run| character.clips.has(run)) {
        goes.push((run, from.unwrap_or_else(|| own(run))));
    }
    if let Some(walk) = roles.walk {
        goes.push((walk, from.unwrap_or_else(|| own(walk))));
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
                character: name.to_owned(),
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

    /// What is wrong with `rows`: a marker over its limit that `known` doesn't list, one that
    /// `known` lists over its ceiling, and one that `known` lists but is within its limit now.
    fn misses(rows: &[Row], known: &[(&str, &str, &str, f32)]) -> Vec<String> {
        let mut wrong = vec![];
        let listed = |r: &Row| {
            known.iter().find(|k| {
                (k.0, k.1, k.2) == (r.character.as_str(), r.clip.as_str(), r.marker.as_str())
            })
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
    fn a_known_marker_over_its_ceiling_fails() {
        let row = |marker: &str, by| Row {
            character: "figure".into(),
            clip: "walk".into(),
            marker: marker.into(),
            kind: Kind::Planted,
            by,
            without_ik: by,
            rate: 1.0,
            speed: 1.0,
            at_rate_one: None,
        };
        let known = [("figure", "walk", "LeftToes", 0.06)];
        assert!(misses(&[row("LeftToes", 0.055)], &known).is_empty());
        assert_eq!(
            misses(&[row("LeftToes", 0.07)], &known),
            ["figure walk LeftToes: 0.07 over its ceiling of 0.06"]
        );
        assert_eq!(
            misses(&[row("LeftToes", 0.01)], &known),
            ["figure walk LeftToes: within its limit, so no longer known over"]
        );
        assert_eq!(
            misses(&[row("LeftToes", 0.055), row("LeftFoot", 0.051)], &known),
            ["figure walk LeftFoot: over its limit"]
        );
        assert_eq!(misses(&[], &known), ["figure walk LeftToes: not measured"]);
    }

    /// A figure's model with a marker file measures its marker, under the figure's name, and a
    /// walk without a run plays at rate 1.
    #[test]
    fn each_marker_of_a_figure_is_measured() {
        let states = kepler_anim::States::new(
            "rest = \"idle\"\n[[state]]\nname = \"idle\"\nclips = [\"idle\"]\nloops = true\n\
             [[state]]\nname = \"walk\"\nclips = [\"walk\"]\nloops = true\nrole = \"walk\"\n",
        )
        .unwrap();
        let markers = r#"{ "markers": [{ "name": "head", "bone": "upper",
            "constraint": { "kind": "look", "target": "foe", "axis": [0, 0, 1] },
            "windows": [[0, 0.5]] }] }"#;
        let character = Character::new(kepler_anim::TEST_FIGURE, Some(markers), &states).unwrap();
        let rows = of("thing", &character, 2.0);
        let head = rows.iter().find(|r| r.marker == "head").expect("{rows:?}");
        assert_eq!(head.character, "thing");
        assert_eq!(head.clip, character.model.clips[0].name);
        assert!(rows.iter().all(|r| r.rate == 1.0), "{rows:?}");
        assert!(table(&rows).contains("head"));
        assert!(of_project(Path::new("no such folder")).is_err());
    }
}
