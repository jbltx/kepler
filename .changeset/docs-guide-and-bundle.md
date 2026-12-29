---
default: minor
---

# A user guide, and a docs bundle at each release

`docs/guide/` is the user guide: getting started, the concepts (determinism, the hub, blocks, agents) and a page for each area: render, physics, UGAS, animation, audio, UI, input and netcode. The render pages that were in `docs/render/` moved there.

`cargo xtask docs` checks the guide, builds the rustdoc of the public crates, and packs `kepler-docs-<version>.tar.gz` with a `manifest.json`. `--extend-css <file>` styles rustdoc with a stylesheet, such as `docs/guide/rustdoc.css`. `cargo xtask rules` checks the guide's front matter, `nav.json`, callouts and links. At each version tag, CI attaches the bundle to the release, updates `versions.json` and tells kepler-cloud.
