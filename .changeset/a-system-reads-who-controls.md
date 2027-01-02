---
default: major
---

# A block system reads which player controls an entity

`Tick::controlled()` gives each entity that a player controls, with that player, and `Tick::player_of(entity)` the player of one entity, or `None`. `Tick::has_attribute(entity, name)` says whether an entity has an attribute, with no error when it lacks one.

Who controls what follows one rule, the one of `Runtime::seat_entity`: the entity of a player's seat among those that their role `controls`, or the placement with their `playerIndex` where no role `controls` anything. Input, cameras and systems all use it, and it follows the seats after a rollback or a restore. `Runtime::player_of` says it the other way round.

Two changes of behaviour come with it:

- A player's input activates abilities on the entity of their seat only, not on every entity that their role controls. A game that relied on one input reaching several entities breaks: give each entity a seat of its own.
- A role's `controls` counts also in a project where no ability is bound to an input: `seat_entity` gives the seat's entity there too, and the content hash holds what each role controls.

The walk block, now 1.1.0, walks a unit for the player who controls it when no `walk_driver` says otherwise, if the unit has `WalkSpeed`. Arena no longer writes `walk_driver`.
