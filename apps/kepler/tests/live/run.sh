#!/usr/bin/env bash
# The done-when test of demo 3, over a bad network: two machines on a Docker network with delay,
# jitter and loss. One runs `kepler play arena --hub`. On the other, headless Chrome plays the hero
# and a scripted player session drives a goblin through the hub. The run ends once the session did.
# Then the replay must play without them and give the hash that the page saw at the end. The network
# turns bad once the page has loaded, and before the page plays and the session starts.
#
#     apps/kepler/tests/live/run.sh <kepler for Linux> <the built page>
#
# The page is what `node apps/player/web/run.mjs build` writes into target/player-web. DELAY, JITTER
# and LOSS change the network of each machine.
set -euo pipefail

if [ $# -ne 2 ]; then
    sed -n '2,12p' "$0" >&2
    exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
kepler=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
page=$(cd "$2" && pwd)
name=kepler-live-$$
work=$(mktemp -d)
image=kepler-live

cleanup() {
    docker rm -f "$name-host" "$name-browser" > /dev/null 2>&1 || true
    docker network rm "$name" > /dev/null 2>&1 || true
    # The machines write as root.
    docker run --rm -v "$work:/work" "$image" rm -rf /work/project /work/shared > /dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT

mkdir -p "$work/project/.kepler" "$work/shared" "$work/tls"
echo '{"members": [{"agent": "claude", "roles": ["player"], "writes": []}]}' \
    > "$work/project/.kepler/hub.json"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 1 \
    -subj /CN=host -addext subjectAltName=DNS:host \
    -keyout "$work/tls/key.pem" -out "$work/tls/cert.pem" 2> /dev/null

docker build --quiet --tag "$image" "$here" > /dev/null
docker network create "$name" > /dev/null
machine=(
    --network "$name" --cap-add NET_ADMIN
    -e "DELAY=${DELAY:-60ms}" -e "JITTER=${JITTER:-30ms}" -e "LOSS=${LOSS:-2%}"
    -v "$kepler:/usr/local/bin/kepler:ro" -v "$here:/test:ro" -v "$work/shared:/shared"
)
docker run --detach --name "$name-host" --hostname host --network-alias host "${machine[@]}" \
    -v "$page:/page:ro" -v "$work/project:/project" -v "$work/tls:/tls:ro" \
    "$image" /test/host.sh > /dev/null
started=$(date +%s)
said() {
    for file in host.log page.json session.json; do
        echo "$file: $(cat "$work/shared/$file" 2> /dev/null)" >&2
    done
    # Headless Chrome can't reach D-Bus in a container, and says so many times.
    echo "chrome.log: $(grep -v dbus "$work/shared/chrome.log" 2> /dev/null | tail -n 30)" >&2
    docker logs "$name-host" >&2 || true
}
if ! docker run --name "$name-browser" "${machine[@]}" "$image" /test/browser.sh; then
    echo "the browser's machine failed" >&2
    said
    exit 1
fi
if [ "$(docker wait "$name-host")" != 0 ]; then
    echo "the host failed" >&2
    said
    exit 1
fi

cat "$work/shared/host.log"
echo "page: $(cat "$work/shared/page.json")"
echo "session: $(cat "$work/shared/session.json")"
checked=$(docker run --rm -v "$kepler:/usr/local/bin/kepler:ro" -v "$work/shared:/shared" \
    "$image" kepler replay check /shared/live.replay)
echo "$checked"

hash=$(sed -n 's/.*"hash":"\([0-9a-f]*\)".*/\1/p' "$work/shared/page.json")
tick=$(sed -n 's/.*"tick":\([0-9]*\).*/\1/p' "$work/shared/page.json")
ticks=$(sed -n 's/^recorded \([0-9]*\) ticks.*/\1/p' "$work/shared/host.log")
fail() {
    echo "$1" >&2
    exit 1
}
[ "$tick" = "$ticks" ] || fail "the page ended at tick $tick, and the host at $ticks"
grep -q "state hash $hash at the end" <<< "$checked" || fail "the replay ends with another hash than the page"
grep -q "hash at the end is $hash" "$work/shared/host.log" || fail "the host ended with another hash than the page"
grep -Eq "with [1-9][0-9]* inputs for the hero and [1-9][0-9]* decisions" "$work/shared/host.log" \
    || fail "the hero or the goblin didn't play"
echo "the page, the host and the replay agree on tick $tick: $hash, in $(( $(date +%s) - started )) s"
