---
default: minor
---

# A project names its figure map and its camera rigs

`presentation.figures` names a file that says which model draws which placement, controller or tag, at what scale, and which clips its animation states play. `presentation.cameras` names a file of cameras: what each follows, where it starts, and which input actions drive its position, rotation and zoom, with ranges and smoothing. `kepler-project` checks both, and names the file and the field of an unknown model, state, entity or action. The engine has no camera mode: a view is a rig the project writes.
