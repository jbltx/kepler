---
default: minor
---

# A nearly straight knee or elbow no longer flips

The IK keeps each limb's knee or elbow on the side it had at the last update, so a clip that holds a leg nearly straight no longer makes the knee jump across. A new clip starts again from the clip's own bend.

A clip can also give a `pole` marker on a knee or elbow bone, with an offset away from the bone, such as `{ "name": "LeftKnee", "bone": "LeftLowerLeg", "offset": [0, 0, 0.5], "constraint": { "kind": "pole" }, "windows": [[0, 1.2]] }`. During its windows the joint faces that point. `Ik::update` now takes the game's targets, as `Ik::pose` does, and `Model::two_bone` takes a `Hint`.
