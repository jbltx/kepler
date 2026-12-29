---
title: Input
order: 6
section: areas
---

# Input

`kepler-input` says which device inputs do which actions (UGAS §11.8). The simulation only ever sees actions, so a player who changes keys changes no state hash, and a replay plays the same after a remap.

## Mappings and remaps

A game's `InputMapping` documents map keys, buttons and sticks to actions, grouped in action sets. A `Mapper` holds them with the remaps of one local player beside them. The documents never change: a remap is kept apart, by a `Store`, in a file of the user or in the browser.

While the game runs, a `Router` turns device inputs into the values of actions, with the action sets that are on.

## A controls menu

`Controls` gives what a controls menu needs:

- the action sets, actions and slots, with the inputs of now;
- rebind, unbind and reset, with a preview of conflicts;
- the modifiers that the documents let the player tune.

`Capture` listens for "press a key or button", and `Look` gives the label and icon of an input for each gamepad and system.
