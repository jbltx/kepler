#!/usr/bin/env bash
# A live run over a bad network: two machines on a Docker network with delay, jitter and loss. One
# runs `kepler play <project> --hub` with the neutral project of `tests/projects/still`. On the other,
# a scripted page plays one role and a scripted player session drives another through the hub. The run
# ends once the session did. Then the replay must play without them and give the hash that the page saw
# at the end. The network turns bad once the page has the state, and before the two play.
#
#     apps/kepler/tests/live/run.sh <kepler for Linux>
#
# DELAY, JITTER and LOSS change the network of each machine.
set -euo pipefail

if [ $# -ne 1 ]; then
    sed -n '2,11p' "$0" >&2
    exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
kepler=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
name=kepler-live-$$
work=$(mktemp -d)
image=kepler-live

cleanup() {
    docker rm -f "$name-host" "$name-players" > /dev/null 2>&1 || true
    docker network rm "$name" > /dev/null 2>&1 || true
    # The machines write as root.
    docker run --rm -v "$work:/work" "$image" rm -rf /work/project /work/shared > /dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT

mkdir -p "$work/project/.kepler" "$work/shared" "$work/tls" "$work/page"
cp -R "$here/../projects/still/." "$work/project"
cat "$here/helper.toml" >> "$work/project/project.toml"
# Nothing draws here, so any page does.
echo '<!doctype html>' > "$work/page/index.html"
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
    -v "$work/page:/page:ro" -v "$work/project:/project" -v "$work/tls:/tls:ro" \
    "$image" /test/host.sh > /dev/null
started=$(date +%s)
said() {
    for file in host.log page.json session.json; do
        echo "$file: $(cat "$work/shared/$file" 2> /dev/null)" >&2
    done
    docker logs "$name-host" >&2 || true
}
if ! docker run --name "$name-players" "${machine[@]}" "$image" /test/players.sh; then
    echo "the players' machine failed" >&2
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
    -v "$work/project:/project:ro" \
    "$image" kepler replay check /shared/live.replay --project /project)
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
grep -Eq "with [1-9][0-9]* inputs of 2 players" "$work/shared/host.log" \
    || fail "the page or the session didn't play"
grep -Eq '"pushed":[1-9]' "$work/shared/page.json" || fail "no push of the page reached the run"
echo "the page, the host and the replay agree on tick $tick: $hash, in $(( $(date +%s) - started )) s"
