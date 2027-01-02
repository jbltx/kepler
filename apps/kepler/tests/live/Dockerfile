# Both machines of the test of a live run, see run.sh. `kepler` and the scripts come in as volumes, so
# this image changes only with its packages. tc of iproute2 makes the network bad.
FROM node:22-trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends iproute2 ca-certificates \
    && rm -rf /var/lib/apt/lists/*
