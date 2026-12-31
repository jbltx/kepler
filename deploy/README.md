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

**6. Check that the hub sees each machine's own address.** It limits what one address may try before it shows a token: 8 connections at once, and 20 new ones a second. If all machines seem to come from one address, these limits hold for all of them together, and one stranger can keep everybody out.

| Setup | The hub sees |
|---|---|
| Docker Engine on Linux, with a published port | the client's address, if Docker's iptables rules handle the port. Its `userland-proxy` gives its own |
| `network_mode: host` on Linux | the client's address |
| A VPN such as WireGuard or Tailscale, routed to the machine | the client's VPN address |
| Docker Desktop on macOS or Windows | Docker's gateway, for every client |
| A NAT, a load balancer or a proxy in front of the hub | that box's address, for every client |

In the last two cases, add `--shared-address` to `command` in `compose.yaml`. It turns off the limits of one address. The limits of all connections without a token together, and those of each agent, still hold. Then keep strangers out with a VPN or a firewall.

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
- **Memory and disk.** The hub keeps only the newest version of each document in memory, and logs what changed. But there is no limit yet on what one agent adds to the log, or on its sessions: an agent with a token can fill the disk, and slowly the memory. Watch the size of `.kepler/local/log.jsonl`, and withdraw the token of an agent that goes wild. [#72](https://github.com/jbltx/kepler/issues/72) is about the rest.
- **A project from a stranger.** Look at `token list` before you start its hub. An archive can bring tokens that the stranger knows.
- **The internet.** Nobody has tested the hub there. Behind a VPN, only machines that you know can try to get in.

# Run a relay for players who can't reach each other

Two players behind home routers often can't connect to each other. A relay forwards their packets: each player connects only to the relay. It reads a room id and a peer id in a header of five bytes, and forwards the rest unchanged. It never sees the game's state, writes no file and needs no volume.

```bash
docker build -f deploy/Dockerfile.relay -t kepler-relay .
docker run -d --name relay --init --read-only --cap-drop ALL --security-opt no-new-privileges:true \
  -p 192.168.1.10:4434:4434/udp kepler-relay
docker logs relay    # shows the certificate's SHA-256, which each peer needs
```

WebTransport is UDP, so the port is published with `/udp`. As for the hub, an address like `4434:4434/udp` opens the port on every network of the machine.

Without Docker, `kepler relay serve --lan` does the same. `kepler relay serve --help` lists the limits: the most rooms, the peers in a room, and how many bytes a second the relay sends for each peer. A peer that sends more is read only once its budget fills again, so one peer can't flood the others. To change them, put them after the image's name with the rest of the command:

```bash
docker run -d --name relay --init --read-only --cap-drop ALL -p 4434:4434/udp kepler-relay \
  relay serve --lan --port 4434 --peers 8 --rate 262144
```

A peer reaches the relay through `kepler_relay::Peer`, around a `kepler_wire::socket::connect` to `https://<relay>:4434` with that hash. `Peer` is a `Transport`, so `kepler-wire`'s client and server can use it as they use a socket.

- **A new certificate at each start.** It is valid 14 days, the most a browser accepts. Restart the relay before then, and give peers the new hash.
- **Everybody can join.** There is no token yet: anyone who reaches the port can join a room whose id they know, and take a peer id. Choose room ids that are hard to guess, and keep strangers out with a VPN or a firewall.
