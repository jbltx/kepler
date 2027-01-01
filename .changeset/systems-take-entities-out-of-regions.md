---
default: minor
---

# Systems take an entity out of the regions

A block system can take an entity out of every region it is in with `Tick::leave_regions`: each region takes back what it applied, as when the entity walks out. `Tick::keep_out_of_regions` keeps an entity out of all regions until the system lets it in again, for example while it is knocked out or teleported.
