//! Regions in a busy scene, for comparing platforms. `tests/regions.rs` runs it natively. As wasm:
//!
//! ```bash
//! cargo build -p kepler-spatial --example region_digest --target wasm32-unknown-unknown
//! node -e 'WebAssembly.instantiate(fs.readFileSync(process.argv[1])).then(({ instance }) =>
//!     console.log(BigInt.asUintN(64, instance.exports.region_digest()).toString(16)))' \
//!     target/wasm32-unknown-unknown/debug/examples/region_digest.wasm
//! ```

use kepler_ecs::{Entity, World};
use kepler_math::{Pcg32, Quat, Transform, Vec3};
use kepler_physics::{Physics, Shape};
use kepler_spatial::{Crossings, Region, RegionId, Regions};

/// Bodies that fall, come and go, and two characters that walk.
#[path = "../../physics/examples/query_digest.rs"]
pub mod query_digest;
use query_digest::Scene;
pub use query_digest::TICKS;

/// The scene with regions that overlap, and that come and go too.
pub struct Zones(pub Scene);

/// What a tick reported: who was inside a region that went, and what the update found.
pub type Report = (Option<(RegionId, Vec<Entity>)>, Crossings);

impl Zones {
    pub fn start() -> Self {
        let mut zones = Self(Scene::start());
        zones.world().add_part(Regions::NAME, Regions::default());
        (0..12).for_each(|i| zones.add(i));
        zones
    }

    /// Without anything in it, to load into.
    pub fn empty() -> World {
        let mut world = Scene::empty();
        world.add_part(Regions::NAME, Regions::default());
        world
    }

    pub fn world(&mut self) -> &mut World {
        &mut self.0.world
    }

    fn add(&mut self, seed: u16) {
        let mut random = Pcg32::new(u64::from(seed), 0);
        let mut one = |size: f32| {
            let steps = random.next_int(-1000, 1001).unwrap();
            f32::from(i16::try_from(steps).unwrap()) / 1000.0 * size
        };
        let size = 0.8 + f32::from(seed % 5) * 0.4;
        let shape = match seed % 3 {
            0 => Shape::Sphere { radius: size },
            1 => Shape::Box {
                half: Vec3::new(size, 0.6, 1.5),
            },
            _ => Shape::Capsule {
                half: size,
                radius: 0.7,
            },
        };
        let position = Vec3::new(one(6.0), 1.0 + one(0.8), one(5.0));
        let axis = Vec3::new(one(1.0), one(1.0), one(1.0));
        let at = Transform {
            position,
            rotation: Quat::from_axis_angle(axis, one(3.0)),
        };
        let mut regions = self.0.world.part_mut::<Regions>(Regions::NAME);
        regions.add(Region { shape, at }).unwrap();
    }

    pub fn tick(&mut self, tick: u16) -> Report {
        self.0.tick(tick);
        if tick.is_multiple_of(5) {
            self.add(100 + tick);
        }
        let mut regions = self.0.world.part_mut::<Regions>(Regions::NAME);
        let removed = tick.is_multiple_of(7).then(|| {
            let id = regions.ids().nth(usize::from(tick % 11)).unwrap();
            (id, regions.remove(id).unwrap())
        });
        let physics = self.0.world.part::<Physics>(Physics::NAME);
        (removed, regions.update(&physics).unwrap())
    }
}

/// One number for what all ticks reported (FNV-1a).
#[unsafe(no_mangle)]
pub extern "C" fn region_digest() -> u64 {
    let mut zones = Zones::start();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut note = |word: u64| {
        for byte in word.to_le_bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for tick in 0..TICKS {
        let (removed, found) = zones.tick(tick);
        let removed = removed.map_or(vec![], |(_, members)| members);
        note(removed.len() as u64);
        removed.iter().for_each(|e| note(e.to_bits()));
        for list in [found.entered, found.stayed, found.left] {
            note(list.len() as u64);
            list.iter().for_each(|(_, e)| note(e.to_bits()));
        }
        // All of the state, which has the ids of the regions too.
        note(zones.world().hash().unwrap());
    }
    hash
}
