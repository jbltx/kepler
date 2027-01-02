//! Attributes, effects, tags and abilities, as [UGAS](https://github.com/jbltx/UGAS) specifies them.
//!
//! All state is in the world, so snapshots and hashes cover it. The [`content`], which designers
//! write, isn't state. An ability starts with [`activate`], [`activate_by_name`] or [`trigger`], and
//! goes on by itself. [`save`] turns the state of one entity into a portable document and back.
//! [`prediction`] lets the owning client of an entity predict its abilities.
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
//! let walker = ControllerDef {
//!     name: "GC_Walker".into(),
//!     attribute_sets: vec![AttributeSet {
//!         name: "Vitals".into(),
//!         attributes: vec![AttributeDef {
//!             name: "Health".into(),
//!             base: 100.0,
//!             min: Some(Bound::Value(0.0)),
//!             max: None,
//!         }],
//!     }],
//!     ..ControllerDef::default()
//! };
//!
//! let mut world = World::new();
//! let content = Content::new(Definitions {
//!     effects: vec![burn],
//!     controllers: vec![walker],
//!     ..Definitions::default()
//! })?;
//! kepler_ugas::install(&mut world, Arc::new(content));
//! let entity = world.spawn();
//! let seed = 7;
//! kepler_ugas::add_controller(&mut world, entity, ControllerId::of("GC_Walker"), seed)?;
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

mod ability;
pub mod content;
mod controller;
pub mod prediction;
mod runtime;
pub mod save;
mod time;
mod trace;
pub mod validation;

pub use ability::{
    AbilityEvent, AbilityEventKind, Anchor, NotActivated, activate, activate_by_name, cancel,
    trigger,
};
pub use content::{
    AbilityId, AttributeId, ControllerId, CurveId, EffectId, InputId, TagId, TeamId,
};
pub use controller::{Grant, GrantHandle, Handle};
pub use runtime::{
    ActiveCue, ActiveEffect, ActiveModifier, Application, CueKind, EffectSpec, Event, EventKind,
    Events, MissingContent, Outcome, Overflow, Rejected, Unfit, View, add_controller, advance,
    apply, apply_from_world, check, content_of, grant, install, remove, set_team, settle, tick,
    ungrant, view,
};
pub use time::Time;
pub use trace::{AppliedBy, Clamp, Note, Noted, Side, Write, take_notes, trace};
