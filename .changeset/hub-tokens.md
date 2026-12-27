---
default: minor
---

# Agents can have a token of their own

`kepler hub token add ada` makes a token for one agent and shows it once. Whoever connects to the hub with it can only be `ada`: other names and other agents' sessions are refused. `kepler hub token remove ada` withdraws it and ends its connections. The hub keeps only a hash. No command uses such a token yet. That comes with the connections from other machines.
