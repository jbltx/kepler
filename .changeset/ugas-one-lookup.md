---
default: patch
---

# Applying an effect is faster again

Each UGAS call looks up its loaded content once instead of three times. Applying an effect costs about 8% fewer instructions.
