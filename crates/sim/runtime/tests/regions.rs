//! Runs the neutral project in `tests/regions`: a region counts an anchor inside only if its tags
//! pass the region's filter at the region's turn (UGAS §17.4). Each scene follows an engine case of
//! the UGAS corpus: E25, E26 and E32.

use std::collections::BTreeMap;
use std::path::Path;

use kepler_replay::Game;
use kepler_runtime::Runtime;
use kepler_ugas::TagId;

fn start() -> Runtime {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("regions");
    let project = kepler_project::load(&source).unwrap_or_else(|problems| panic!("{problems:#?}"));
    Runtime::new(&project, BTreeMap::new(), 3).unwrap()
}

/// How often the instance has each tag, or one below it.
fn tags<const N: usize>(runtime: &Runtime, instance: &str, names: [&str; N]) -> [usize; N] {
    let entity = runtime.entity(instance).unwrap();
    let seen = kepler_ugas::view(runtime.world(), entity).unwrap();
    names.map(|name| seen.all_tag_count(TagId::of(name)))
}

/// E25: Vault, after Gate, sees the tag that Gate granted in the same evaluation. Crypt comes
/// before Yard, so it doesn't at load, and does at the next evaluation.
#[test]
fn a_filter_reads_tags_granted_earlier_in_the_evaluation() {
    let mut runtime = start();
    assert_eq!(tags(&runtime, "a", ["Pass.Gate", "Zone.Vault"]), [1, 1]);
    assert_eq!(tags(&runtime, "b", ["Pass.Yard", "Zone.Crypt"]), [1, 0]);
    runtime.tick().unwrap();
    assert_eq!(tags(&runtime, "a", ["Pass.Gate", "Zone.Vault"]), [1, 1]);
    assert_eq!(tags(&runtime, "b", ["Pass.Yard", "Zone.Crypt"]), [1, 1]);
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
}

/// E26: entries come before exits, so the sailor boards with the pass of the dock it leaves. At
/// the next evaluation it no longer matches, and has left the ship while inside it.
#[test]
fn a_filter_sees_the_tag_of_a_region_being_left() {
    let mut runtime = start();
    assert_eq!(
        tags(&runtime, "sailor", ["Pass.Dock", "State.Aboard"]),
        [1, 0]
    );
    runtime.tick().unwrap();
    assert_eq!(
        tags(&runtime, "sailor", ["Pass.Dock", "State.Aboard"]),
        [0, 1]
    );
    runtime.tick().unwrap();
    assert_eq!(
        tags(&runtime, "sailor", ["Pass.Dock", "State.Aboard"]),
        [0, 0]
    );
    let entity = runtime.entity("sailor").unwrap();
    let physics = runtime
        .world()
        .part::<kepler_physics::Physics>(kepler_physics::Physics::NAME);
    let x = physics.transform(entity).unwrap().position.x;
    assert!(x > 10.0, "the sailor is in the ship at {x}");
}

/// E32: the car owns a tag below the required one and is in; the walker inside isn't. As a ghost
/// the car has left, and once the ghost's effect ends it enters again.
#[test]
fn a_region_filter_requires_and_excludes_tags() {
    let mut runtime = start();
    assert_eq!(tags(&runtime, "car", ["Zone.Lane", "State.Ghost"]), [1, 1]);
    assert_eq!(tags(&runtime, "walker", ["Zone.Lane"]), [0]);
    runtime.tick().unwrap();
    assert_eq!(tags(&runtime, "car", ["Zone.Lane", "State.Ghost"]), [0, 1]);
    let mut lane = vec![];
    for _ in 0..40 {
        runtime.tick().unwrap();
        lane.push(tags(&runtime, "car", ["Zone.Lane", "State.Ghost"]));
        assert_eq!(tags(&runtime, "walker", ["Zone.Lane"]), [0]);
    }
    let back = lane
        .iter()
        .position(|t| *t == [1, 0])
        .expect("the car enters again");
    assert!(lane[..back].iter().all(|t| *t == [0, 1]), "{lane:?}");
    assert!(lane[back..].iter().all(|t| *t == [1, 0]), "{lane:?}");
}
