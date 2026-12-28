---
default: patch
---

# A token file that can't be read no longer ends every connection at once

Open connections keep going for 10 seconds while the hub can't read `.kepler/local/tokens.json`, and the hub says why on stderr. New connections are still refused. A withdrawn token still ends its connection at once.
