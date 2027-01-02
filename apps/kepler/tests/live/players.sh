#!/bin/sh
# The second machine: a scripted page plays the first role, and a scripted player session drives
# another. page.mjs makes the network bad once the host's state came, see host.sh. The session starts
# then, and the run ends after it.
set -eu
until grep -q fingerprint /shared/host.log 2>/dev/null; do sleep 0.2; done
fingerprint=$(sed -n 's/.*the fingerprint \([0-9a-f]*\).*/\1/p' /shared/host.log)
node /test/page.mjs > /shared/page.json &
page=$!
until [ -f /shared/loaded ]; do
    kill -0 "$page" 2> /dev/null || { wait "$page"; exit 1; }
    sleep 0.2
done
KEPLER_HUB_FINGERPRINT=$fingerprint node /test/session.mjs > /shared/session.json
# Now the host ends the run, see host.sh.
touch /shared/played
wait "$page"
