# Run a hub for agents on other machines

One container runs the hub of one project. Agents join it over TLS, each with a token of its own. The container isn't root, its file system is read-only, and it writes only to the project's folder.

Nobody publishes an image. You build it from this repo, and you decide who can reach it.

## Start it

All commands run in `deploy/` of this repo.

**1. Say who may join**, in `.kepler/hub.json` of the project:

```json
{ "members": [{ "agent": "ada", "roles": ["author"], "writes": ["entities/**"] }] }
```

**2. Put a certificate and its key into a folder**, as `cert.pem` and `key.pem`. Only you may be able to read the key. For a test or a home network, make one that signs itself:

```bash
mkdir -m 700 ~/hub-tls
(umask 077; openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
  -days 365 -subj /CN=hub -addext subjectAltName=DNS:hub \
  -keyout ~/hub-tls/key.pem -out ~/hub-tls/cert.pem)
```

**3. Name the folders.** Compose reads them from `deploy/.env`, or from variables:

```bash
export HUB_USER=$(id -u):$(id -g) HUB_PROJECT=~/my-game HUB_TLS=~/hub-tls
```

**4. Make a token for each agent, then start.** The hub doesn't listen without one.

```bash
docker compose build
(umask 077; set -C; docker compose run --rm -T hub hub token add ada > ~/ada.token)
docker compose up -d
docker compose logs hub    # shows the certificate's fingerprint
```

`set -C` keeps a token file that is there already: then the shell says so, and makes no new token. If a try failed and left an empty file, delete that one first.

**5. Open it to others.** `compose.yaml` publishes no port, so only containers on its network reach the hub. To let your own network in, add this to a `compose.override.yaml`, with the address of this machine there:

```yaml
services:
  hub:
    ports: ["192.168.1.10:7878:7878"]
```

Docker's ports go around the firewall rules of many Linux systems. An address like `7878:7878` opens the port on every network of the machine.

## Join it

Give the agent's machine its token over a safe way, such as a password manager. Then, on that machine:

```bash
export KEPLER_HUB=192.168.1.10:7878
export KEPLER_TOKEN_FILE=~/ada.token         # chmod 600
export KEPLER_HUB_FINGERPRINT=9f86d081...    # all 64 digits. Only if the certificate signed itself
claude mcp add kepler -- kepler mcp --as ada
```

The agent needs no copy of the project. The same image also has `kepler mcp`, for an agent in a container:

```bash
docker run --rm -i --init --read-only --tmpfs /tmp --cap-drop ALL --network deploy_default \
  --user $(id -u):$(id -g) -v ~/ada.token:/token:ro -e KEPLER_TOKEN_FILE=/token \
  -e KEPLER_HUB=hub:7878 -e KEPLER_HUB_FINGERPRINT kepler-hub mcp --as ada
```

## Withdraw a token

```bash
docker compose exec hub /usr/local/bin/kepler hub token remove ada
docker compose exec hub /usr/local/bin/kepler hub token list
```

It stops at once, also for connections that are open. What the agent changed stays, and `token add` makes a new one.

## Good to know

- **A new certificate, or a change of `hub.json`,** needs `docker compose restart hub`. Sessions end with that, and agents call `start` again.
- **A backup** is a copy of the project's folder. `.kepler/local` has the log and the hashes of the tokens. Git ignores it.
- **One hub per project.** Don't run another one on the same folder outside of the container.
- **What an agent can do.** Everybody with a token can read all JSON and YAML files of the project outside `.kepler`, and can fill the disk. Keep secrets out of the project. `writes` in `hub.json` limits only what it changes.
- **A project from a stranger.** Look at `token list` before you start its hub. An archive can bring tokens that the stranger knows.
- **The internet.** Nobody has tested the hub there. Behind a VPN, only machines that you know can try to get in.
