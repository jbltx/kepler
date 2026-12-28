//! What a tick brought, for whoever shows it. All of it comes from the events of UGAS.

use crate::Arena;
use kepler_ecs::Entity;
use kepler_replay::Game;
use kepler_ugas::content::{AbilityDef, Duration, Magnitude, Task};
use kepler_ugas::{AbilityEventKind, CueKind, EventKind, Events};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Happened {
    /// Somebody started an ability, at the start of the tick.
    Cast {
        by: Entity,
        /// How long it takes until the ability reaches its target.
        seconds: f64,
        /// How long until the next one. `None` if there is no cooldown, or one without a fixed length.
        cooldown: Option<f64>,
    },
    /// The effect of an ability reached somebody.
    Hit { target: Entity },
}

/// A gameplay cue of the last tick, for a sound or a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cued<'a> {
    pub target: Entity,
    /// The tag of the cue, such as `GameplayCue.Character.Damage`.
    pub tag: &'a str,
    /// The name of the effect that shows it.
    pub effect: &'a str,
    pub kind: CueKind,
}

impl Arena {
    /// The cues of the last tick, in the order UGAS sent them.
    #[must_use]
    pub fn cues(&self) -> Vec<Cued<'_>> {
        let events = self.world().resource::<Events>();
        let content = &self.setup().content;
        let cued = events.as_slice().iter().filter_map(|event| {
            let EventKind::Cue { kind, tag } = event.kind else {
                return None;
            };
            let effect = content.effect(event.effect)?;
            let tag = effect.cues.iter().find(|cue| cue.id() == tag)?;
            Some(Cued {
                target: event.target,
                tag: tag.name(),
                effect: &effect.name,
                kind,
            })
        });
        cued.collect()
    }

    /// What happened in the last tick and in the inputs before it, in the order of UGAS: first the
    /// casts, then the hits.
    #[must_use]
    pub fn happened(&self) -> Vec<Happened> {
        let events = self.world().resource::<Events>();
        let casts = events.abilities().iter().filter_map(|event| {
            let ability = self.setup().content.ability(event.ability)?;
            (event.kind == AbilityEventKind::Activated).then(|| Happened::Cast {
                by: event.owner,
                seconds: seconds_to_hit(ability),
                cooldown: self.cooldown(ability),
            })
        });
        let hits = events.as_slice().iter().filter(|event| {
            let mut abilities = self.abilities();
            event.kind == EventKind::Applied
                && abilities.any(|ability| {
                    ability.tasks.iter().any(|task| {
                        matches!(task, Task::ApplyEffectToTarget { effect, .. } if *effect == event.effect)
                    })
                })
        });
        let hits = hits.map(|event| Happened::Hit {
            target: event.target,
        });
        casts.chain(hits).collect()
    }

    /// The abilities that somebody here has.
    fn abilities(&self) -> impl Iterator<Item = &AbilityDef> {
        let ids: Vec<_> = self
            .actors()
            .filter_map(|actor| kepler_ugas::view(self.world(), actor.entity))
            .flat_map(|view| view.grants().iter().map(|g| g.ability).collect::<Vec<_>>())
            .collect();
        let content = &self.setup().content;
        ids.into_iter().filter_map(|id| content.ability(id))
    }

    fn cooldown(&self, ability: &AbilityDef) -> Option<f64> {
        match self.setup().content.effect(ability.cooldown?)?.duration {
            Duration::HasDuration(Magnitude::Value(seconds)) => Some(seconds),
            _ => None,
        }
    }
}

fn seconds_to_hit(ability: &AbilityDef) -> f64 {
    let tasks = ability.tasks.iter();
    tasks
        .take_while(|task| !matches!(task, Task::ApplyEffectToTarget { .. }))
        .map(|task| match task {
            Task::WaitDelay(seconds) => *seconds,
            _ => 0.0,
        })
        .sum()
}
