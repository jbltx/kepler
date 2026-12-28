#!/bin/sh
# The second machine: headless Chrome plays the hero, and a scripted player session drives a goblin.
# hero.mjs makes the network bad once the page has loaded, see host.sh. The session starts then.
set -eu
until grep -q fingerprint /shared/host.log 2>/dev/null; do sleep 0.2; done
fingerprint=$(sed -n 's/.*the fingerprint \([0-9a-f]*\).*/\1/p' /shared/host.log)
node /test/hero.mjs > /shared/page.json &
hero=$!
until [ -f /shared/loaded ]; do
    kill -0 "$hero" 2> /dev/null || { wait "$hero"; exit 1; }
    sleep 0.2
done
KEPLER_HUB_FINGERPRINT=$fingerprint node /test/session.mjs > /shared/session.json
wait "$hero"
