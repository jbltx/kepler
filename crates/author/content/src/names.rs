//! Where documents name things, and where they define them.

use crate::report::at;
use crate::{Kind, Value};

/// What a name stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Target {
    Attribute,
    AttributeSet,
    Effect,
    Ability,
    Controller,
    Curve,
    Tag,
    Scene,
    InputAction,
    InputActionSet,
    InputModifier,
}

impl Target {
    /// As in "`X` is an effect".
    pub fn with_article(self) -> &'static str {
        match self {
            Self::Attribute => "an attribute",
            Self::AttributeSet => "an attribute set",
            Self::Effect => "an effect",
            Self::Ability => "an ability",
            Self::Controller => "a controller",
            Self::Curve => "a curve",
            Self::Tag => "a tag",
            Self::Scene => "a scene",
            Self::InputAction => "an input action",
            Self::InputActionSet => "an input action set",
            Self::InputModifier => "an input modifier",
        }
    }
}

/// A place in the documents of a kind: the keys on the way to it, with dots in between. `*` is each
/// item of a list, `=` each key of a map. `+` is each task of a list, also those inside a task.
type Place = (Kind, &'static str, Target);

/// Where a name refers to something. These are places in the long form.
const REFERENCES: &[Place] = {
    use Kind as K;
    use Target as T;
    &[
        (K::AttributeSet, "attributes.*.min", T::Attribute),
        (K::AttributeSet, "attributes.*.max", T::Attribute),
        (K::AttributeSet, "dependencies.*", T::AttributeSet),
        (K::GameplayAbility, "abilityTags.*", T::Tag),
        (K::GameplayAbility, "blockAbilitiesWithTags.*", T::Tag),
        (K::GameplayAbility, "cancelAbilitiesWithTags.*", T::Tag),
        (K::GameplayAbility, "activationRequiredTags.*", T::Tag),
        (K::GameplayAbility, "activationBlockedTags.*", T::Tag),
        (K::GameplayAbility, "activationOwnedTags.*", T::Tag),
        (K::GameplayAbility, "cost", T::Effect),
        (K::GameplayAbility, "cooldown", T::Effect),
        (K::GameplayAbility, "tasks.+.params.effectClass", T::Effect),
        (K::GameplayAbility, "tasks.+.params.inputId", T::InputAction),
        (K::GameplayAbility, "tasks.+.params.eventTag", T::Tag),
        (K::GameplayAbility, "tasks.+.params.tag", T::Tag),
        (K::GameplayAbility, "tasks.+.params.requireTags.*", T::Tag),
        (K::GameplayAbility, "tasks.+.params.excludeTags.*", T::Tag),
        (
            K::GameplayController,
            "attributeSets.*.name",
            T::AttributeSet,
        ),
        (
            K::GameplayController,
            "attributeSets.*.attributes.*.name",
            T::Attribute,
        ),
        (
            K::GameplayController,
            "abilities.*.abilityClass",
            T::Ability,
        ),
        (K::GameplayController, "abilities.*.inputId", T::InputAction),
        (
            K::GameplayController,
            "startupEffects.*.effectClass",
            T::Effect,
        ),
        (K::GameplayController, "ownedTags.*", T::Tag),
        (K::GameplayEffect, "duration.backingAttribute", T::Attribute),
        (K::GameplayEffect, "duration.curve", T::Curve),
        (K::GameplayEffect, "duration.dataTag", T::Tag),
        (
            K::GameplayEffect,
            "area.radius.backingAttribute",
            T::Attribute,
        ),
        (K::GameplayEffect, "area.radius.curve", T::Curve),
        (K::GameplayEffect, "area.radius.dataTag", T::Tag),
        (K::GameplayEffect, "area.requireTags.*", T::Tag),
        (K::GameplayEffect, "area.excludeTags.*", T::Tag),
        (K::GameplayEffect, "modifiers.*.attribute", T::Attribute),
        (
            K::GameplayEffect,
            "modifiers.*.magnitude.backingAttribute",
            T::Attribute,
        ),
        (K::GameplayEffect, "modifiers.*.magnitude.curve", T::Curve),
        (K::GameplayEffect, "modifiers.*.magnitude.dataTag", T::Tag),
        (K::GameplayEffect, "grantedTags.*", T::Tag),
        (K::GameplayEffect, "effectTags.*", T::Tag),
        (K::GameplayEffect, "applicationRequiredTags.*", T::Tag),
        (K::GameplayEffect, "applicationBlockedTags.*", T::Tag),
        (K::GameplayEffect, "removeEffectsWithTags.*", T::Tag),
        (K::GameplayEffect, "gameplayCues.*", T::Tag),
        (K::GameplayEffect, "expirationEffects.*", T::Effect),
        (
            K::GameplayEffect,
            "grantedAbilities.*.abilityClass",
            T::Ability,
        ),
        (
            K::GameplayEffect,
            "grantedAbilities.*.inputId",
            T::InputAction,
        ),
        (K::InputAction, "tags.actionTags.*", T::Tag),
        (K::InputActionSet, "actions.*", T::InputAction),
        (K::InputActionSet, "activationTags.requiredTags.*", T::Tag),
        (K::InputActionSet, "activationTags.blockedTags.*", T::Tag),
        (K::InputMapping, "actionSet", T::InputActionSet),
        (K::InputMapping, "bindings.*.action", T::InputAction),
        (K::InputMapping, "bindings.*.modifiers.*", T::InputModifier),
        (K::InputMapping, "bindings.*.tags.requiredTags.*", T::Tag),
        (K::Scene, "extends.*", T::Scene),
        (K::Scene, "placements.*.controller", T::Controller),
        (K::Scene, "placements.*.startupTags.*", T::Tag),
        (
            K::Scene,
            "placements.*.startupEffects.*.effectClass",
            T::Effect,
        ),
        (K::Scene, "placements.*.attributeOverrides.=", T::Attribute),
        (K::Scene, "regions.*.appliedEffects.*", T::Effect),
        (K::Scene, "regions.*.grantedTags.*", T::Tag),
        (K::Scene, "regions.*.filter.requireTags.*", T::Tag),
        (K::Scene, "regions.*.filter.excludeTags.*", T::Tag),
        (K::Scene, "spawnPoints.*.tags.*", T::Tag),
    ]
};

/// Where a name is given. A tag can still be in its short form here.
const DEFINITIONS: &[Place] = {
    use Kind as K;
    use Target as T;
    &[
        (K::AttributeSet, "name", T::AttributeSet),
        (K::AttributeSet, "attributes.*.name", T::Attribute),
        (K::Curve, "name", T::Curve),
        (K::GameplayAbility, "name", T::Ability),
        (K::GameplayController, "name", T::Controller),
        (K::GameplayEffect, "name", T::Effect),
        (K::GameplayTag, "tags.*", T::Tag),
        (K::GameplayTag, "tags.*.tag", T::Tag),
        (K::InputAction, "name", T::InputAction),
        (K::InputActionSet, "name", T::InputActionSet),
        (K::InputModifier, "name", T::InputModifier),
        (K::Scene, "name", T::Scene),
    ]
};

/// `Vitals.Health` names the attribute `Health` (§6.5).
pub(crate) fn bare(name: &str) -> &str {
    name.split_once('.')
        .map_or(name, |(_, attribute)| attribute)
}

/// What to do with a name at a path.
type Visit<'a> = dyn FnMut(Target, &mut String, &str) + 'a;

/// Runs `visit` with each name in a document that refers to something.
pub(crate) fn each_reference(kind: Kind, document: &mut Value, visit: &mut Visit) {
    each(REFERENCES, kind, document, visit);
}

/// Runs `visit` with each name that a document defines.
pub(crate) fn each_definition(kind: Kind, document: &mut Value, visit: &mut Visit) {
    each(DEFINITIONS, kind, document, visit);
}

/// Runs `visit` with each name of an attribute that a document refers to.
pub(crate) fn each_attribute(
    kind: Kind,
    document: &mut Value,
    visit: &mut dyn FnMut(&mut String, &str),
) {
    each_reference(kind, document, &mut |target, name, path| {
        if target == Target::Attribute {
            visit(name, path);
        }
    });
}

fn each(places: &[Place], kind: Kind, document: &mut Value, visit: &mut Visit) {
    for (_, place, target) in places.iter().filter(|(of, ..)| *of == kind) {
        let mut visit = |name: &mut String, path: &str| visit(*target, name, path);
        walk(document, Some(place), &mut String::new(), &mut visit);
    }
}

fn walk(
    value: &mut Value,
    place: Option<&str>,
    path: &mut String,
    visit: &mut dyn FnMut(&mut String, &str),
) {
    let Some(place) = place else {
        if let Value::Text(name) = value {
            visit(name, path);
        }
        return;
    };
    let (step, rest) = match place.split_once('.') {
        Some((step, rest)) => (step, Some(rest)),
        None => (place, None),
    };
    match (value, step) {
        (Value::List(items), "*" | "+") => {
            for (i, item) in items.iter_mut().enumerate() {
                at(path, &i.to_string(), |path| {
                    walk(item, rest, path, visit);
                    if step == "+" {
                        // No document is deep enough for this recursion to matter.
                        let inside = format!("params.tasks.{place}");
                        walk(item, Some(&inside), path, visit);
                    }
                });
            }
        }
        (Value::Map(map), "=") => {
            for (key, _) in map.entries_mut() {
                let step = key.clone();
                at(path, &step, |path| visit(key, path));
            }
        }
        (Value::Map(map), key) => {
            if let Some(value) = map.get_mut(key) {
                at(path, key, |path| walk(value, rest, path, visit));
            }
        }
        _ => {}
    }
}
