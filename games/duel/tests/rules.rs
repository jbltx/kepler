//! The rules at their edges: the first tick after an attack, a round with no pause, and a stage
//! too small for two bodies.

use kepler_duel::{Action, Duel, Pad, Rules, State, Strike, step};

fn light() -> Pad {
    Pad {
        light: true,
        ..Pad::default()
    }
}

#[test]
fn a_held_light_attack_starts_again_on_the_first_tick_after_recovery() {
    let rules = Rules::default();
    let total = rules.light.startup + rules.light.active + rules.light.recovery;
    let mut state = Duel::new(rules).state();
    for _ in 0..=total {
        step(&rules, &mut state, [light(), Pad::default()]);
    }
    assert_eq!(
        state.fighters[0].action,
        Action::Attack {
            strike: Strike::Light,
            frame: 0,
            landed: false
        }
    );
}

#[test]
fn a_block_on_the_first_tick_after_recovery_holds() {
    let rules = Rules::default();
    let total = rules.light.startup + rules.light.active + rules.light.recovery;
    let mut state = Duel::new(rules).state();
    step(&rules, &mut state, [light(), Pad::default()]);
    for _ in 1..total {
        step(&rules, &mut state, [Pad::default(); 2]);
        assert!(matches!(state.fighters[0].action, Action::Attack { .. }));
    }
    let block = Pad {
        block: true,
        ..Pad::default()
    };
    step(&rules, &mut state, [block, Pad::default()]);
    assert_eq!(state.fighters[0].action, Action::Block);
}

fn knocked_out(rules: &Rules) -> State {
    let mut state = Duel::new(*rules).state();
    state.fighters[1].health = 0;
    step(rules, &mut state, [Pad::default(); 2]);
    state
}

#[test]
fn without_a_round_pause_a_knock_out_scores_once() {
    let rules = Rules {
        round_pause: 0,
        ..Rules::default()
    };
    let mut state = knocked_out(&rules);
    for _ in 0..3 {
        step(&rules, &mut state, [Pad::default(); 2]);
    }
    assert_eq!(state.rounds, [Some(0)]);
    assert_eq!(state.winner, None);
    assert_eq!(state.round, 2);
    assert_eq!(state.fighters[1].health, rules.health);
}

#[test]
fn with_a_round_pause_the_next_round_waits_for_it() {
    let rules = Rules::default();
    let mut state = knocked_out(&rules);
    assert_eq!((state.round, state.pause), (1, rules.round_pause));
    for _ in 0..rules.round_pause {
        step(&rules, &mut state, [Pad::default(); 2]);
    }
    assert_eq!((state.round, state.pause), (2, 0));
    assert_eq!(state.rounds, [Some(0)]);
}

#[test]
fn a_stage_too_small_for_two_bodies_is_refused() {
    let with = |from: &str, to: &str| Rules::from_json(&kepler_duel::RULES.replace(from, to));
    assert!(with("\"half_width\": 4000", "\"half_width\": 100").is_err());
    assert!(with("\"half_width\": 4000", "\"half_width\": 399").is_err());
    assert!(with("\"half_width\": 4000", "\"half_width\": 400").is_ok());
    assert!(with("\"body\": 400", "\"body\": 0").is_err());
    assert!(with("\"body\": 400", "\"body\": -10").is_err());
}

#[test]
fn the_smallest_stage_moves_without_a_panic() {
    let rules = Rules::from_json(
        &kepler_duel::RULES.replace("\"half_width\": 4000", "\"half_width\": 400"),
    )
    .unwrap();
    let mut state = Duel::new(rules).state();
    let right = Pad {
        right: true,
        ..Pad::default()
    };
    for _ in 0..60 {
        step(&rules, &mut state, [right, Pad::default()]);
    }
    assert_eq!(state.fighters[1].x - state.fighters[0].x, rules.body);
}
