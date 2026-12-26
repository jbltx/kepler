//! Attributes, effects and tags, as [UGAS](https://github.com/jbltx/UGAS) specifies them.
//!
//! All state is in the world, so snapshots and hashes cover it. The [`content`], which designers
//! write, isn't state.
//!
//! ```
//! use kepler_ecs::{Schedule, World};
//! use kepler_ugas::{AttributeId, ControllerId, EffectId, EffectSpec, content::*};
//! use std::sync::Arc;
//!
//! let burn = EffectDef {
//!     name: "GE_Burn".into(),
//!     duration: Duration::HasDuration(Magnitude::Value(3.0)),
//!     period: Some(Period { seconds: 0.5, execute_on_application: false }),
//!     modifiers: vec![Modifier {
//!         attribute: AttributeId::of("Health"),
//!         operation: Operation::Add,
//!         magnitude: Magnitude::Value(-5.0),
//!         channel: None,
//!     }],
//!     ..EffectDef::default()
//! };
//! let hero = ControllerDef {
//!     name: "GC_Hero".into(),
//!     attributes: vec![AttributeDef {
//!         name: "Health".into(),
//!         base: 100.0,
//!         min: Some(Bound::Value(0.0)),
//!         max: None,
//!     }],
//!     owned_tags: vec![],
//! };
//!
//! let mut world = World::new();
//! kepler_ugas::install(&mut world, Arc::new(Content::new(vec![burn], vec![hero])?));
//! let entity = world.spawn();
//! kepler_ugas::add_controller(&mut world, entity, ControllerId::of("GC_Hero"))?;
//! kepler_ugas::apply(&mut world, entity, EffectSpec::new(EffectId::of("GE_Burn")))?;
//!
//! let mut schedule = Schedule::new();
//! schedule.add("ugas", kepler_ugas::tick);
//! for _ in 0..70 {
//!     schedule.tick(&mut world)?;
//! }
//! let view = kepler_ugas::view(&world, entity).unwrap();
//! assert_eq!(view.current(AttributeId::of("Health")), Some(90.0));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

pub mod content;
mod controller;
mod runtime;
mod time;

pub use content::{AttributeId, ControllerId, EffectId, TagId};
pub use controller::Handle;
pub use runtime::{
    ActiveCue, Application, CueKind, EffectSpec, Event, EventKind, Events, MissingContent, Outcome,
    Overflow, Rejected, View, add_controller, advance, apply, check, install, remove, settle, tick,
    view,
};
pub use time::Time;
