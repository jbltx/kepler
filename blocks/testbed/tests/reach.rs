//! The reach block in the testbed: a reacher chases a mark, and tries `ReachAbility` on it once
//! within reach. The testbed's `ReachEffect` adds 1 to the mark's `Size`. The test writes
//! `chase_targets` itself, in place of a perception block.

mod support;

use kepler_replay::Game;
use kepler_runtime::Runtime;
use kepler_ugas::{AttributeId, TagId};
use support::{component, cooked, down, native, perceive, start_with};

/// The wind-up and cooldown of the block's `ReachAbility`, in ticks.
const WIND_UP: u32 = 24;
const COOLDOWN: u32 = 114;

fn size(runtime: &Runtime, who: &str) -> f64 {
    let who = support::entity(runtime, who);
    let view = kepler_ugas::view(runtime.world(), who).unwrap();
    view.current(AttributeId::of("Size")).unwrap()
}

fn cooling(runtime: &Runtime, who: &str) -> bool {
    let who = support::entity(runtime, who);
    let view = kepler_ugas::view(runtime.world(), who).unwrap();
    view.all_tag_count(TagId::of("Cooldown.Reach")) > 0
}

fn ticks(runtime: &mut Runtime, ticks: u32) {
    for _ in 0..ticks {
        runtime.tick().unwrap();
    }
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
}

/// Ticks until `who` reaches somebody, at most 5 s.
fn until_reached(runtime: &mut Runtime, who: &str) {
    for _ in 0..300 {
        runtime.tick().unwrap();
        if component(runtime, "chase_reached", who).is_some() {
            assert_eq!(runtime.take_failures(), Vec::<String>::new());
            return;
        }
    }
    panic!("{who} reached nobody");
}

#[test]
fn whom_it_reaches_takes_the_effect_after_the_wind_up_and_again_after_the_cooldown() {
    let mut runtime = native("reach");
    perceive(&mut runtime, "reacher", &["reached"]);
    until_reached(&mut runtime, "reacher");
    // It started in the same tick: the chase runs first.
    assert!(cooling(&runtime, "reacher"));
    assert!((size(&runtime, "reached") - 1.0).abs() < 1e-9);

    ticks(&mut runtime, WIND_UP - 2);
    assert!((size(&runtime, "reached") - 1.0).abs() < 1e-9);
    ticks(&mut runtime, 4);
    assert!((size(&runtime, "reached") - 2.0).abs() < 1e-9);

    // Only once while it cools down, though it still reaches the mark.
    ticks(&mut runtime, COOLDOWN - WIND_UP - 6);
    assert!(component(&runtime, "chase_reached", "reacher").is_some());
    assert!((size(&runtime, "reached") - 2.0).abs() < 1e-9);
    ticks(&mut runtime, WIND_UP + 6);
    assert!((size(&runtime, "reached") - 3.0).abs() < 1e-9);
}

#[test]
fn an_agent_without_the_ability_only_reaches() {
    let mut runtime = native("without");
    perceive(&mut runtime, "walker-3", &["reached"]);
    until_reached(&mut runtime, "walker-3");
    ticks(&mut runtime, 120);
    assert!(component(&runtime, "chase_reached", "walker-3").is_some());
    assert!((size(&runtime, "reached") - 1.0).abs() < 1e-9);
    assert!(!cooling(&runtime, "walker-3"));
}

#[test]
fn a_dead_agent_tries_nothing() {
    let mut runtime = native("dead");
    perceive(&mut runtime, "reacher", &["reached"]);
    until_reached(&mut runtime, "reacher");
    ticks(&mut runtime, WIND_UP + 2);
    assert!((size(&runtime, "reached") - 2.0).abs() < 1e-9);

    down(&mut runtime, "reacher");
    ticks(&mut runtime, 2 * COOLDOWN);
    assert!((size(&runtime, "reached") - 2.0).abs() < 1e-9);
    assert!(!cooling(&runtime, "reacher"));
}

/// The block's crate cooked to wasm gives the bits of the native one.
#[test]
fn wasm_and_native_agree() {
    let wasm = cooked("reach", &["Reach"], "agree-cook");
    let play = |mut runtime: Runtime| {
        perceive(&mut runtime, "reacher", &["reached"]);
        perceive(&mut runtime, "walker-3", &["reached"]);
        let hashes = (0..300)
            .map(|_| {
                runtime.tick().unwrap();
                runtime.world().hash().unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(runtime.take_failures(), Vec::<String>::new());
        (hashes, size(&runtime, "reached"))
    };
    let native = play(native("agree-native"));
    let wasm = play(start_with("reach", wasm, "agree-wasm"));
    // Two hits in 5 s: the first after the wind-up, the next after the cooldown.
    assert!((native.1 - 3.0).abs() < 1e-9, "{}", native.1);
    assert_eq!(native, wasm);
}
