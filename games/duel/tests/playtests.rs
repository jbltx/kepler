//! Each script in `playtests/` holds, headless.

use kepler_duel::{Rules, playtest};
use std::fs;
use std::path::Path;

#[test]
fn every_playtest_holds() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("playtests");
    let mut names: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    names.sort();
    assert!(names.len() >= 8, "{names:?}");
    let mut failed = vec![];
    for path in &names {
        let script = fs::read_to_string(path).unwrap();
        if let Err(why) = playtest::run(Rules::default(), &script) {
            failed.push(format!("{}:\n{why}", path.display()));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

#[test]
fn a_wrong_expectation_is_named_with_its_step_and_tick() {
    let script = r#"{ "steps": [
        { "hold": [["right"], []], "ticks": 2 },
        { "expect": 0, "x_at_least": 0, "action": "Block" },
        { "round": 3, "winner": 1, "rounds": [1] }
    ] }"#;
    let why = playtest::run(Rules::default(), script)
        .map(drop)
        .unwrap_err();
    assert_eq!(
        why.lines().collect::<Vec<_>>(),
        [
            "step 1, tick 2: action Walk is not Block",
            "step 1, tick 2: x -720 is below 0",
            "step 2, tick 2: round 1 is not 3",
            "step 2, tick 2: winner None is not Some(1)",
            "step 2, tick 2: rounds [] are not [Some(1)]",
        ]
    );
}

#[test]
fn a_script_that_makes_no_sense_is_refused() {
    let run = |s: &str| playtest::run(Rules::default(), s).map(drop).unwrap_err();
    assert!(run(r#"{ "steps": [{ "hold": [["kick"], []], "ticks": 1 }] }"#).contains("kick"));
    assert!(run(r#"{ "steps": [{ "expect": 2, "health": 1 }] }"#).contains("no fighter 2"));
    assert!(run(r#"{ "steps": [{ "wave": 1 }] }"#).contains("did not match"));
}

#[test]
fn rules_that_would_break_the_game_are_refused() {
    let rules = kepler_duel::RULES.replace("\"chip_divisor\": 5", "\"chip_divisor\": 0");
    assert!(Rules::from_json(&rules).is_err());
    assert!(Rules::from_json("{}").is_err());
}
