---
default: minor
---

# An empty YAML document and a number with a leading zero are refused

A YAML file with an empty document, such as one a last `---` leaves, is refused now, as UGAS §1.3 asks. So is a number with a leading zero, such as `0010.5`, even where YAML 1.1 and 1.2 read it the same.
