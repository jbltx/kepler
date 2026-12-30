---
default: patch
---

# Culling stats keep the newest answer of the card, and `--trace` says how long a draw took on the clock

When the card answered for two frames before the next read, `Stats::culling.heard` could keep the older one. It now keeps the newest. `kepler-render-samples --bench --trace` said `cpu` for the time of each draw, but that time is on the clock, waits for the card included: it now says `draw took`.
