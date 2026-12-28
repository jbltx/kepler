#!/bin/sh
# The first machine: arena live, with the hub, for the page and for agents on the other machine.
set -eu
# The network turns bad once the page has loaded, as for a person who loaded it before: its 16 MB
# would take minutes with this loss. Each machine delays what it sends, so a round trip takes about
# twice the delay.
(
    until [ -f /shared/loaded ]; do sleep 0.2; done
    tc qdisc add dev eth0 root netem delay "$DELAY" "$JITTER" loss "$LOSS"
) &
cd /project
(umask 077; kepler hub token add claude > /shared/claude.token)
exec kepler play arena --hub --bind 0.0.0.0 --port 8114 --page /page --ticks "$TICKS" \
    --out /shared/live.replay --listen 0.0.0.0:7878 --cert /tls/cert.pem --key /tls/key.pem \
    > /shared/host.log
