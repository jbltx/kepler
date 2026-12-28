---
default: minor
---

# Controls menus: rebind, unbind, capture, action sets that turn on and off, and prompts

`kepler-input` has the API that a controls menu built with the game UI needs, and runs the actions while the game plays. None of it reaches the simulation, so no state hash changes.

- `Controls` lists the action sets, their actions and the slots of each binding on this platform, with the input of now and the side of a composite. It previews the conflicts of a change, rebinds, unbinds, and resets one action, one set or everything. It refuses the inputs that the game reserves (Escape and Start unless the game says otherwise) and devices that the platform doesn't allow.
- `Controls::tune` lets the player change the modifiers whose document says `userConfigurable`, such as a dead zone or the mouse sensitivity, within the ranges of the schema. `save` and `load` keep them with the keys.
- `Capture` listens for "press a key or button" on the chosen devices, with a cancel input and a timeout. It ignores reserved inputs, keys that were already down, and a nudge of the mouse or a stick for a button. A stick moved past half way gives the whole stick to a slot of a stick.
- `Router` turns device inputs into the values of actions. Action sets turn on and off at runtime. A set with a higher priority goes first, an exclusive set such as a menu blocks the sets below it, and an action with `consumeInput` hides its inputs from lower bindings, so Shift+F leaves F alone. It runs composites (WASD to a 2D axis), chords, sticks, and the modifiers DeadZone, Sensitivity, AxisInvert, AxisScale, AxisSwizzle, RadialScaling, Normalize, TriggerThreshold, Clamp and the Exponential and SCurve response curves.
- `Look::prompt` gives the label and the icon name of an input for Xbox, PlayStation, Nintendo and generic pads, and for the keys of Windows, macOS and Linux. XR controllers have the inputs `XR.Left.Trigger` and the like, as `Custom` inputs of the device `XR`.
- `Store::part` keeps another part of the player's settings, such as `graphics`, beside the keys. A part over `Store::LIMIT` (64 KiB) or the platform's own limit is refused.
- `Mapper::current` gives `None` for a slot that the player unbound, and `Binding` has the `priority` and `modifiers` of its document.
