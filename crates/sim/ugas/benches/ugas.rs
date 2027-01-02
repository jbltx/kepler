//! Benchmarks for `cargo xtask benches`. It counts the instructions of each `bench_*` function
//! under callgrind: only that call, not the setup around it. `cargo bench` runs each once.

use std::{hint::black_box, sync::Arc};

use kepler_ecs::{Entity, World};
use kepler_ugas::{
    AttributeId, ControllerId, EffectId, EffectSpec,
    content::{
        AttributeDef, AttributeSet, Bound, Content, ControllerDef, Definitions, Duration,
        EffectDef, Magnitude, Modifier, Operation, Period,
    },
};

const TARGETS: u64 = 100;

fn modifier(attribute: &str, operation: Operation, magnitude: f64) -> Modifier {
    Modifier {
        attribute: AttributeId::of(attribute),
        operation,
        magnitude: Magnitude::Value(magnitude),
        channel: None,
    }
}

fn attribute(name: &str, base: f64) -> AttributeDef {
    AttributeDef {
        name: name.into(),
        base,
        min: Some(Bound::Value(0.0)),
        max: None,
    }
}

/// A walker with a few attributes, and an effect that lasts, ticks and changes two of them.
fn world() -> (World, Vec<Entity>) {
    let curse = EffectDef {
        name: "GE_Curse".into(),
        duration: Duration::HasDuration(Magnitude::Value(10.0)),
        period: Some(Period {
            seconds: 1.0,
            execute_on_application: true,
        }),
        modifiers: vec![
            modifier("Health", Operation::Add, -3.0),
            modifier("Armor", Operation::Multiply, 0.9),
        ],
        ..EffectDef::default()
    };
    let walker = ControllerDef {
        name: "GC_Walker".into(),
        attribute_sets: vec![AttributeSet {
            name: "Vitals".into(),
            attributes: vec![
                attribute("Health", 100.0),
                attribute("Energy", 50.0),
                attribute("Armor", 20.0),
                attribute("Speed", 5.0),
            ],
        }],
        ..ControllerDef::default()
    };
    let content = Content::new(Definitions {
        effects: vec![curse],
        controllers: vec![walker],
        ..Definitions::default()
    })
    .expect("valid content");
    let mut world = World::new();
    kepler_ugas::install(&mut world, Arc::new(content));
    let targets = (0..TARGETS)
        .map(|seed| {
            let e = world.spawn();
            kepler_ugas::add_controller(&mut world, e, ControllerId::of("GC_Walker"), seed)
                .expect("a known controller");
            e
        })
        .collect();
    (world, targets)
}

/// The same effect on each target.
#[inline(never)]
fn bench_apply_effect(world: &mut World, targets: &[Entity]) {
    for &target in targets {
        let spec = EffectSpec::new(EffectId::of("GE_Curse"));
        black_box(kepler_ugas::apply(world, target, spec).expect("applies"));
    }
}

fn main() {
    let (mut world, targets) = world();
    bench_apply_effect(black_box(&mut world), black_box(&targets));
    black_box(world.hash().expect("no NaN"));
}
