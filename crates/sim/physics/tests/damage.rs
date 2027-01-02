//! Damaged and made up snapshots. Each one loads or is an error that changes nothing, and what loads
//! can step without a NaN.
//!
//! The cases are the same in every run, and a failed check prints the last one. A crash in Jolt
//! prints nothing. Then run this again with `-- --nocapture --test-threads=1`: the last line is the
//! case that crashed.

use kepler_ecs::codec::{Reader, Writer};
use kepler_ecs::{Entity, Part, World};
use kepler_math::{Pcg32, Vec3};
use kepler_physics::{Body, Heights, Joint, Motion, Physics, Shape};
use std::collections::BTreeMap;

/// What a game has: a floor, terrain, a pile, a sleeper, a chain, two characters, and contacts of a
/// body that is gone. `seed` changes only numbers, so all of these have the same objects.
fn game(seed: u8, ticks: usize) -> (Physics, Vec<Entity>) {
    let mut entities = World::new();
    let mut p = Physics::default();
    let mut add = |p: &mut Physics, shape: Shape, motion, x: f32, y: f32| {
        let e = entities.spawn();
        p.add_body(e, Body::new(shape, motion, Vec3::new(x, y, 0.0)));
        e
    };
    let ball = Shape::Sphere { radius: 0.5 };
    let half = Vec3::new(0.5, 0.5, 0.5);
    let floor = Vec3::new(6.0, 1.0, 6.0);
    add(
        &mut p,
        Shape::Box { half: floor },
        Motion::Static,
        0.0,
        -1.0,
    );
    let hills = (0..64u8).map(|i| f32::from((i % 7 + seed) % 5) * 0.1);
    let hills = Heights::new(8, 1.0, hills.collect()).unwrap();
    add(&mut p, Shape::Terrain(hills), Motion::Static, 10.0, -0.5);
    let shift = f32::from(seed) * 0.01;
    for y in [0.5, 1.5] {
        let x = shift * y;
        add(&mut p, Shape::Box { half }, Motion::Dynamic, x, y);
    }
    let gone = add(&mut p, ball.clone(), Motion::Dynamic, 0.0, 2.45);
    let links = [8.0, 9.0, 10.0].map(|x| add(&mut p, ball.clone(), Motion::Dynamic, x, 1.0));
    for pair in links.windows(2) {
        p.add_joint(Joint {
            a: pair[0],
            b: pair[1],
            anchor_a: Vec3::X * 0.5,
            anchor_b: Vec3::X * -0.5,
            cone: 0.3,
            twist: [-0.1, 0.1],
        });
    }
    let walkers = vec![entities.spawn(), entities.spawn()];
    p.add_character(walkers[0], Vec3::new(-2.0, 0.9, 0.0));
    p.add_character(walkers[1], Vec3::new(0.0, 3.0 + shift, 3.0));
    let walk = walk(&walkers);
    (0..ticks).for_each(|_| p.step(&walk));
    p.remove_body(gone);
    (p, walkers)
}

fn walk(walkers: &[Entity]) -> BTreeMap<Entity, [f32; 2]> {
    walkers.iter().map(|&e| (e, [1.0, 0.0])).collect()
}

fn save(p: &Physics) -> Vec<u8> {
    let mut out = Writer::new();
    p.save(&mut out).unwrap();
    out.into_bytes()
}

/// Loads damaged bytes into one world, again and again.
struct Victim {
    physics: Physics,
    home: Vec<u8>,
    walk: BTreeMap<Entity, [f32; 2]>,
    loaded: u32,
    refused: u32,
}

impl Victim {
    fn new() -> Self {
        let (physics, walkers) = game(9, 7);
        Self {
            home: save(&physics),
            physics,
            walk: walk(&walkers),
            loaded: 0,
            refused: 0,
        }
    }

    fn try_bytes(&mut self, case: &str, bytes: &[u8]) {
        println!("{case}");
        if self.physics.load(&mut Reader::new(bytes)).is_err() {
            assert_eq!(save(&self.physics), self.home, "an error changes nothing");
            self.refused += 1;
            return;
        }
        self.loaded += 1;
        for _ in 0..3 {
            self.physics.step(&self.walk);
            assert_eq!(self.physics.check_finite(), Ok(()));
        }
        self.physics.load(&mut Reader::new(&self.home)).unwrap();
    }

    /// So that a test can't pass because all or none of its cases load.
    fn assert_saw_both(&self) {
        println!("{} loaded, {} refused", self.loaded, self.refused);
        assert!(self.loaded > 20 && self.refused > 20);
    }
}

#[test]
fn any_changed_byte_is_an_error_or_harmless() {
    let good = save(&game(0, 30).0);
    let mut victim = Victim::new();
    for at in 0..good.len() {
        for flip in [0x01, 0x80, 0xff] {
            let mut bad = good.clone();
            bad[at] ^= flip;
            victim.try_bytes(&format!("byte {at} ^ {flip:#x}"), &bad);
        }
    }
    victim.assert_saw_both();
}

/// Counts, ids and floats that somebody would try.
#[test]
fn any_changed_number_is_an_error_or_harmless() {
    let good = save(&game(0, 30).0);
    let numbers = [
        0,
        1,
        65_536,
        u32::MAX,
        f32::MAX.to_bits(),
        9.0e21f32.to_bits(),
        (-1.7e19f32).to_bits(),
        1.0e-30f32.to_bits(),
    ];
    let mut victim = Victim::new();
    for at in 0..good.len() - 3 {
        for number in numbers {
            let mut bad = good.clone();
            bad[at..at + 4].copy_from_slice(&number.to_le_bytes());
            victim.try_bytes(&format!("bytes {at}.. = {number:#x}"), &bad);
        }
    }
    victim.assert_saw_both();
}

#[test]
fn a_cut_snapshot_is_an_error() {
    let good = save(&game(0, 30).0);
    let mut victim = Victim::new();
    for end in 0..good.len() {
        victim.try_bytes(&format!("cut at {end}"), &good[..end]);
    }
    assert_eq!(victim.loaded, 0);
}

#[test]
fn a_mix_of_two_worlds_is_an_error_or_harmless() {
    let worlds = [(0, 30), (0, 31), (5, 30), (0, 200), (3, 0)].map(|(s, t)| save(&game(s, t).0));
    let mut random = Pcg32::new(1, 0);
    let mut below = |limit: usize| random.next_u32() as usize % limit;
    let mut victim = Victim::new();
    for round in 0..10_000 {
        let (to, from) = (&worlds[below(5)], &worlds[below(5)]);
        let start = below(to.len().min(from.len()));
        let length = below(400);
        // Often the same place in both, where the parts fit.
        let source = if below(2) == 0 {
            start
        } else {
            below(from.len())
        };
        let part = &from[source..(source + length).min(from.len())];
        let end = (start + length).min(to.len());
        let bad = [&to[..start], part, &to[end..]].concat();
        victim.try_bytes(&format!("mix {round}"), &bad);
    }
    victim.assert_saw_both();
}
