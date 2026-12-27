---
default: minor
---

# Agents on other machines can join the hub

`kepler hub serve --listen <ip>:<port> --cert <pem> --key <pem>` also lets agents on other machines in, with TLS 1.3 and a token for each agent. There is no way to listen for them without both. The hub limits the connections and the rate of each agent and each address.

On the other machine, `kepler mcp`, the commands of `kepler hub` and `kepler-editor --remote` join with `KEPLER_HUB` and `KEPLER_TOKEN_FILE`, and need no copy of the project. For a certificate that signed itself, set `KEPLER_HUB_FINGERPRINT` to the fingerprint that `serve` prints.

`Trouble` has two new cases, `Away` and `Refused`.
