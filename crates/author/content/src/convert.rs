//! Turns documents into what `kepler-ugas` runs.
//!
//! The documents are in their long form, and [`links`](crate::links) reports the names that nothing
//! has. So a missing one is skipped here without a word.

use crate::fields::{Fields, Found};
use crate::scene::{self, Scene};
use crate::value::clip;
use crate::{Document, Kind};
use kepler_ugas::content::{
    AbilityDef, AbilityGrant, Affiliation, AttributeDef, AttributeSet, Bound, Content,
    ControllerDef, CurveDef, Definitions, Duration, EffectDef, ExecutionPolicy, Magnitude,
    Modifier, Operation, OverflowPolicy, PRESENTATION, Period, Tag, Task,
};
use kepler_ugas::{AbilityId, AttributeId, CurveId, EffectId, InputId, TagId, Time};
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

const NO_NETWORK: &str = "the engine has no network";

#[derive(Default)]
pub(crate) struct Converter {
    pub found: Found,
    pub definitions: Definitions,
    /// The names of all inputs that trigger an ability.
    inputs: BTreeSet<String>,
    /// Where each effect of a document is in the definitions.
    effects: BTreeMap<EffectId, usize>,
    sets: BTreeMap<String, Set>,
    /// Where each controller is in the definitions, and whether it has all of its attribute sets.
    pub controllers: BTreeMap<String, (usize, bool)>,
}

struct Set {
    def: AttributeSet,
    /// The sets that it needs.
    needs: Vec<String>,
}

/// Converts all documents and adds what is wrong. If there are problems, the result is incomplete.
pub(crate) fn convert(documents: &[Document], found: Found) -> (Definitions, Vec<Scene>, Found) {
    let mut converter = Converter {
        found,
        ..Converter::default()
    };
    let of = |kind| documents.iter().filter(move |d| d.kind == kind);
    of(Kind::Curve).for_each(|document| converter.curve(document));
    of(Kind::GameplayEffect).for_each(|document| converter.effect(document));
    of(Kind::GameplayAbility).for_each(|document| converter.ability(document));
    of(Kind::AttributeSet).for_each(|document| converter.attribute_set(document));
    of(Kind::GameplayController).for_each(|document| converter.controller(document));
    let scenes = of(Kind::Scene).map(|document| scene::convert(document, &mut converter));
    let scenes = scenes.collect();
    for kind in [Kind::GcSnapshot, Kind::WorldSave] {
        for document in of(kind) {
            let message = "a save isn't part of the game, so it is left out".into();
            document.tell(&mut converter.found.notes, "", "unsupported", message);
        }
    }
    converter.definitions.inputs = converter.inputs.into_iter().collect();
    (converter.definitions, scenes, converter.found)
}

fn name(fields: &mut Fields) -> String {
    fields.text("name").unwrap_or_default().to_owned()
}

fn tags(fields: &mut Fields, key: &'static str) -> Vec<Tag> {
    fields.texts(key).map(Tag::new).collect()
}

fn tag_ids(fields: &mut Fields, key: &'static str) -> Vec<TagId> {
    fields.texts(key).map(TagId::of).collect()
}

fn effect_id(fields: &mut Fields, key: &'static str) -> Option<EffectId> {
    fields.text(key).map(EffectId::of)
}

fn affiliation(fields: &mut Fields, key: &'static str) -> Option<Affiliation> {
    Some(match fields.text(key)? {
        "Any" => Affiliation::Any,
        "Allied" => Affiliation::Allied,
        "Hostile" => Affiliation::Hostile,
        "Neutral" => Affiliation::Neutral,
        "SelfOnly" => Affiliation::SelfOnly,
        // The schema allows no other.
        _ => Affiliation::ExcludeSelf,
    })
}

impl Converter {
    fn curve(&mut self, document: &Document) {
        let mut fields = Fields::new(document);
        let mut points = Vec::new();
        for mut point in fields.maps("points") {
            if let (Some(x), Some(y)) = (point.number("in"), point.number("out")) {
                points.push((x, y));
            }
            point.finish(&mut self.found);
        }
        let name = name(&mut fields);
        fields.finish(&mut self.found);
        self.definitions.curves.push(CurveDef { name, points });
    }

    fn magnitude(&mut self, fields: Option<Fields>) -> Magnitude {
        let Some(mut fields) = fields else {
            return Magnitude::Value(0.0);
        };
        let kind = fields.text("type").unwrap_or_default();
        if kind != "ScalableFloat" {
            let message = format!("Kepler can't use `{kind}` yet, only `ScalableFloat`");
            fields.problem(&mut self.found, "type", "unsupported", message);
            return Magnitude::Value(0.0);
        }
        let value = fields.number("value");
        // `Level` is the only one that there is.
        fields.text("curveInput");
        let curve = fields.text("curve").map(CurveId::of);
        fields.finish(&mut self.found);
        match curve {
            Some(curve) => Magnitude::Curve {
                curve,
                factor: value.unwrap_or(1.0),
            },
            None => Magnitude::Value(value.unwrap_or_default()),
        }
    }

    fn grants(&mut self, fields: &mut Fields, key: &'static str) -> Vec<AbilityGrant> {
        let mut grants = Vec::new();
        for mut entry in fields.maps(key) {
            let ability = entry.text("abilityClass").unwrap_or_default();
            let level = entry.whole::<u32>("level", &mut self.found);
            let input = entry.text("inputId");
            self.inputs.extend(input.map(str::to_owned));
            entry.finish(&mut self.found);
            grants.push(AbilityGrant {
                ability: AbilityId::of(ability),
                level: level.and_then(NonZeroU32::new).unwrap_or(NonZeroU32::MIN),
                input: input.map(InputId::of),
            });
        }
        grants
    }

    fn effect(&mut self, document: &Document) {
        let mut fields = Fields::new(document);
        let duration = match fields.text("durationPolicy") {
            Some("HasDuration") => {
                let length = fields.map("duration");
                Duration::HasDuration(self.magnitude(length))
            }
            Some("Infinite") => Duration::Infinite,
            _ => Duration::Instant,
        };
        let period = fields.map("period").map(|mut period| {
            let seconds = period.number("period").unwrap_or_default();
            let execute_on_application = period.is_true("executeOnApplication");
            period.finish(&mut self.found);
            Period {
                seconds,
                execute_on_application,
            }
        });
        // The engine loads it, but refuses each application (UGAS §9.1 test 6).
        if period.is_some_and(|p| p.seconds > 0.0 && !Time::ZERO.tells_apart(p.seconds)) {
            let message = "Kepler runs no period below 1/6000 s: each application would fail";
            fields.problem(&mut self.found, "period", "unsupported", message.into());
        }
        let mut modifiers = Vec::new();
        for mut modifier in fields.maps("modifiers") {
            let magnitude = modifier.map("magnitude");
            modifiers.push(Modifier {
                attribute: AttributeId::of(modifier.text("attribute").unwrap_or_default()),
                operation: match modifier.text("operation") {
                    Some("Multiply") => Operation::Multiply,
                    Some("AddPost") => Operation::AddPost,
                    Some("Override") => Operation::Override,
                    _ => Operation::Add,
                },
                magnitude: self.magnitude(magnitude),
                channel: modifier.text("channel").map(str::to_owned),
            });
            modifier.finish(&mut self.found);
        }
        let effect = EffectDef {
            name: name(&mut fields),
            duration,
            period,
            modifiers,
            calculations: Vec::new(),
            granted_tags: tags(&mut fields, "grantedTags"),
            granted_abilities: self.grants(&mut fields, "grantedAbilities"),
            effect_tags: tags(&mut fields, "effectTags"),
            required_tags: tag_ids(&mut fields, "applicationRequiredTags"),
            blocked_tags: tag_ids(&mut fields, "applicationBlockedTags"),
            execution_policy: match fields.text("executionPolicy") {
                Some("RunInSequence") => ExecutionPolicy::RunInSequence,
                Some("RunInMerge") => ExecutionPolicy::RunInMerge,
                _ => ExecutionPolicy::RunInParallel,
            },
            max_instances: fields.whole("maxInstances", &mut self.found),
            overflow_policy: match fields.text("overflowPolicy") {
                Some("RefreshDuration") => OverflowPolicy::RefreshDuration,
                Some("ReplaceOldest") => OverflowPolicy::ReplaceOldest,
                _ => OverflowPolicy::Reject,
            },
            priority: fields
                .whole("priority", &mut self.found)
                .unwrap_or_default(),
            cues: tags(&mut fields, "gameplayCues"),
            remove_effects_with: tag_ids(&mut fields, "removeEffectsWithTags"),
            expiration_effects: fields
                .texts("expirationEffects")
                .map(EffectId::of)
                .collect(),
        };
        fields.finish(&mut self.found);
        let alone = Definitions {
            effects: vec![effect.clone()],
            ..Definitions::default()
        };
        self.accepts(document, alone);
        let effects = &mut self.definitions.effects;
        self.effects
            .insert(EffectId::of(&effect.name), effects.len());
        effects.push(effect);
    }

    /// Asks the engine about one definition. For all of them together, it names only the first one
    /// that is wrong.
    fn accepts(&mut self, document: &Document, alone: Definitions) {
        // If something of the document is left out already, the answer can be about that.
        let told = |p: &crate::Problem| {
            let left_out = p.rule == "unsupported" || p.rule == "limit";
            left_out && p.source == document.source && p.document == document.index
        };
        if self.found.problems.list.iter().any(told) {
            return;
        }
        if let Err(wrong) = Content::new(alone) {
            let message = format!("Kepler can't run this: {}", wrong.why);
            document.tell(&mut self.found.problems, "", "unsupported", message);
        }
    }

    fn ability(&mut self, document: &Document) {
        let mut fields = Fields::new(document);
        if let Some(instancing @ "Multiple") = fields.text("instancing") {
            let message = format!("Kepler can't use `{instancing}` yet, only `Single`");
            fields.problem(&mut self.found, "instancing", "unsupported", message);
        }
        if let Some(mut validation) = fields.map("asyncValidation")
            && validation.is_true("required")
        {
            let message = format!("an ability can't wait for a server yet: {NO_NETWORK}");
            validation.problem(&mut self.found, "required", "unsupported", message);
        }
        let mut tasks = Vec::new();
        for task in fields.maps("tasks") {
            tasks.extend(self.task(task));
        }
        let ability = AbilityDef {
            name: name(&mut fields),
            ability_tags: tags(&mut fields, "abilityTags"),
            block_abilities_with: tag_ids(&mut fields, "blockAbilitiesWithTags"),
            cancel_abilities_with: tag_ids(&mut fields, "cancelAbilitiesWithTags"),
            required_tags: tag_ids(&mut fields, "activationRequiredTags"),
            blocked_tags: tag_ids(&mut fields, "activationBlockedTags"),
            owned_tags: tags(&mut fields, "activationOwnedTags"),
            cost: effect_id(&mut fields, "cost"),
            cooldown: effect_id(&mut fields, "cooldown"),
            max_range: fields.number("maxRange"),
            target: affiliation(&mut fields, "target"),
            tasks,
            async_validation: None,
        };
        self.check_payment(&fields, &ability);
        fields.finish(&mut self.found);
        self.definitions.abilities.push(ability);
    }

    /// What UGAS §8.3 asks of a cost and a cooldown. The engine would leave the ability out.
    fn check_payment(&mut self, fields: &Fields, ability: &AbilityDef) {
        for (key, id) in [("cost", ability.cost), ("cooldown", ability.cooldown)] {
            let Some(at) = id.and_then(|id| self.effects.get(&id)) else {
                continue;
            };
            let effect = &self.definitions.effects[*at];
            let mut why = Vec::new();
            if key == "cost" && effect.duration != Duration::Instant {
                why.push("a cost is an instant effect, and this one lasts");
            }
            let below = |tag: &Tag| tag.name().starts_with("Cooldown.");
            if key == "cooldown" && !effect.granted_tags.iter().any(below) {
                why.push("a cooldown is an effect that lasts and grants a tag below `Cooldown`");
            }
            if !effect.remove_effects_with.is_empty() {
                why.push("this effect removes others, and no cost or cooldown may do that");
            }
            for why in why {
                fields.problem(&mut self.found, key, "reference", why.into());
            }
        }
    }

    fn task(&mut self, mut task: Fields) -> Option<Task> {
        let found = &mut self.found;
        let kind = task.text("type").unwrap_or_default();
        task.later("tickInterval", "no task here ticks", found);
        task.later("priority", "no task here ticks", found);
        if PRESENTATION.contains(&kind) {
            let why = "whoever shows this task has to read them from the document";
            task.later("params", why, found);
            task.finish(found);
            return Some(Task::Presentation(kind.into()));
        }
        let known = [
            "WaitDelay",
            "ApplyEffectToOwner",
            "RemoveEffectFromOwner",
            "ApplyEffectToTarget",
        ];
        if !known.contains(&kind) {
            let known = [&known[..], &PRESENTATION].concat().join("`, `");
            let kind = clip(kind);
            let message = format!("Kepler has no task `{kind}` yet. It has `{known}`");
            task.problem(found, "type", "unsupported", message);
            return None;
        }
        let params = task.map("params");
        task.finish(found);
        // The schema wants the parameters of all of these.
        let mut params = params?;
        let effect = effect_id(&mut params, "effectClass");
        let task = match kind {
            "WaitDelay" => params.number("duration").map(Task::WaitDelay),
            "ApplyEffectToOwner" => effect.map(Task::ApplyEffectToOwner),
            "RemoveEffectFromOwner" => effect.map(Task::RemoveEffectFromOwner),
            _ => {
                let max_range = params.number("maxRange");
                let affiliation = affiliation(&mut params, "affiliation");
                let require = tag_ids(&mut params, "requireTags");
                let exclude = tag_ids(&mut params, "excludeTags");
                effect.map(|effect| {
                    if require.is_empty() && exclude.is_empty() {
                        Task::ApplyEffectToTarget {
                            effect,
                            max_range,
                            affiliation,
                        }
                    } else {
                        Task::ApplyEffectToTagged {
                            effect,
                            max_range,
                            affiliation,
                            require,
                            exclude,
                        }
                    }
                })
            }
        };
        params.finish(found);
        task
    }

    fn attribute_set(&mut self, document: &Document) {
        let mut fields = Fields::new(document);
        let mut attributes = Vec::new();
        for mut attribute in fields.maps("attributes") {
            // It says how to show the attribute.
            attribute.text("category");
            attribute.later("replicationMode", NO_NETWORK, &mut self.found);
            let mut bound = |key| {
                let name = attribute.text(key).map(AttributeId::of);
                let value = attribute.number(key).map(Bound::Value);
                name.map(Bound::Attribute).or(value)
            };
            attributes.push(AttributeDef {
                min: bound("min"),
                max: bound("max"),
                name: name(&mut attribute),
                base: attribute.number("defaultBaseValue").unwrap_or_default(),
            });
            attribute.finish(&mut self.found);
        }
        let name = name(&mut fields);
        let needs = fields.texts("dependencies").map(str::to_owned).collect();
        fields.finish(&mut self.found);
        let def = AttributeSet { name, attributes };
        self.sets.insert(def.name.clone(), Set { def, needs });
    }

    fn controller(&mut self, document: &Document) {
        let mut fields = Fields::new(document);
        let found = &mut self.found;
        fields.later("replicationMode", NO_NETWORK, found);
        fields.later("ownerActor", "a controller is on one entity", found);
        fields.later("avatarActor", "a controller is on one entity", found);

        let mut attribute_sets: Vec<AttributeSet> = Vec::new();
        let mut needs = Vec::new();
        let mut complete = true;
        for mut entry in fields.maps("attributeSets") {
            let Some(name) = entry.text("name") else {
                let message = "`name` is missing: it says which attribute set".into();
                entry
                    .document
                    .tell(&mut found.problems, entry.path(), "required", message);
                continue;
            };
            let listed = entry.maps("attributes");
            let path = entry.at("name");
            entry.finish(found);
            let Some(set) = self.sets.get(name) else {
                complete = false;
                continue;
            };
            if attribute_sets.iter().any(|other| other.name == name) {
                let message = format!("`{name}` is in the list twice: keep one");
                document.tell(&mut found.problems, &path, "duplicate", message);
                complete = false;
                continue;
            }
            if !found.pay(document, &path, || set_cost(&set.def)) {
                complete = false;
                continue;
            }
            needs.extend(set.needs.iter().map(|need| (path.clone(), need)));
            let mut def = set.def.clone();
            rebase(&mut def, listed, found);
            attribute_sets.push(def);
        }
        for (path, need) in needs {
            if complete && !attribute_sets.iter().any(|set| set.name == *need) {
                let need = clip(need);
                let message = format!("this set needs the set `{need}`: add it to the controller");
                document.tell(&mut found.problems, &path, "reference", message);
            }
        }

        let controller = ControllerDef {
            name: name(&mut fields),
            attribute_sets,
            abilities: self.grants(&mut fields, "abilities"),
            owned_tags: tags(&mut fields, "ownedTags"),
            team: fields.text("team").map(str::to_owned),
        };
        fields.finish(&mut self.found);
        if complete {
            let alone = Definitions {
                controllers: vec![ControllerDef {
                    // They need the rest of the content.
                    abilities: Vec::new(),
                    ..controller.clone()
                }],
                ..Definitions::default()
            };
            self.accepts(document, alone);
        }
        let controllers = &mut self.definitions.controllers;
        self.controllers
            .insert(controller.name.clone(), (controllers.len(), complete));
        controllers.push(controller);
    }
}

/// Roughly the memory of a copy.
fn set_cost(set: &AttributeSet) -> usize {
    let attributes = set.attributes.iter();
    let attributes = attributes.map(|a| size_of::<AttributeDef>() + a.name.len());
    size_of::<AttributeSet>() + set.name.len() + attributes.sum::<usize>()
}

/// Roughly the memory of a copy, without its name.
pub(crate) fn controller_cost(controller: &ControllerDef) -> usize {
    // A tag also has the ids of all its parents.
    let ids = |tag: &Tag| (1 + tag.name().matches('.').count()) * size_of::<TagId>();
    let tags = controller.owned_tags.iter();
    let tags = tags.map(|tag| size_of::<Tag>() + tag.name().len() + ids(tag));
    size_of::<ControllerDef>()
        + controller
            .attribute_sets
            .iter()
            .map(set_cost)
            .sum::<usize>()
        + controller.abilities.len() * size_of::<AbilityGrant>()
        + tags.sum::<usize>()
        + controller.team.as_ref().map_or(0, String::len)
}

/// Puts a controller's own Base Values into its copy of a set.
fn rebase(set: &mut AttributeSet, listed: Vec<Fields>, found: &mut Found) {
    let mut seen = BTreeSet::new();
    for mut entry in listed {
        let Some(name) = entry.text("name") else {
            let message = "`name` is missing: it says which attribute".into();
            entry
                .document
                .tell(&mut found.problems, entry.path(), "required", message);
            continue;
        };
        let base = entry.number("baseValue");
        if !seen.insert(name) {
            let message = format!("`{name}` is in the list twice: keep one");
            entry.problem(found, "name", "duplicate", message);
        }
        let mut attributes = set.attributes.iter_mut();
        match attributes.find(|attribute| attribute.name == name) {
            Some(attribute) => attribute.base = base.unwrap_or(attribute.base),
            None => {
                let message = format!("the set `{}` has no attribute `{name}`", clip(&set.name));
                // If no set has it, there is a problem already.
                let path = entry.at("name");
                if !found.has(entry.document, &path) {
                    entry.problem(found, "name", "reference", message);
                }
            }
        }
        entry.finish(found);
    }
}
