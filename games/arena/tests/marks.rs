//! The markers of arena's models, as `cargo xtask anim` measures them: every clip of each figure,
//! at the speeds where the player shows its walk and its run.

use kepler_anim::Kind;
use kepler_player::marks::{Row, of_project, table};
use std::path::Path;

fn rows() -> Vec<Row> {
    of_project(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// None is known to be over its limit. Both feet of each figure's walk and run are planted, toes
/// and ankles, so the gate sees them.
#[test]
fn every_marker_of_arenas_clips_is_within_its_limit() {
    let rows = rows();
    let over: Vec<&Row> = rows.iter().filter(|r| !r.is_within_limit()).collect();
    assert!(over.is_empty(), "{over:#?}\n{}", table(&rows));
    for who in ["player-1", "Goblin"] {
        for clip in ["walk", "run"] {
            let feet = rows.iter().filter(|r| r.character == who && r.clip == clip);
            let planted = feet.filter(|r| r.kind == Kind::Planted).count();
            assert_eq!(planted, 4, "{who} {clip}\n{}", table(&rows));
        }
    }
}

/// The IK holds the feet: no marker misses by more with it, and most of the feet are held within
/// a centimetre.
#[test]
fn the_ik_holds_the_feet() {
    let rows = rows();
    for row in &rows {
        assert!(row.by <= row.without_ik + 1e-3, "{row:?}");
    }
    let held = rows.iter().filter(|r| r.by < 0.01).count();
    assert!(
        held * 10 >= rows.len() * 9,
        "{held} of {}\n{}",
        rows.len(),
        table(&rows)
    );
}

/// At rate 1 the walks slide metres: the rate follows the speed.
#[test]
fn at_rate_one_the_walks_slide_over_the_limit() {
    let rows = rows();
    let walks: Vec<_> = rows.iter().filter(|r| r.clip == "walk").collect();
    assert!(!walks.is_empty());
    for row in walks {
        let before = row.at_rate_one.unwrap();
        assert!(before > 4.0 * Kind::Planted.limit(), "{row:?}");
    }
}
