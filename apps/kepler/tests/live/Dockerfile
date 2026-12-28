# Both machines of the test of a live run, see run.sh. `kepler`, the page and the scripts come in as
# volumes, so this image changes only with its packages.
FROM node:22-trixie-slim
# Chromium draws with WebGPU on Mesa's Vulkan for the CPU, lavapipe: no graphics card needed. Its own
# SwiftShader has no swap chain for a canvas. tc of iproute2 makes the network bad.
RUN apt-get update \
    && apt-get install -y --no-install-recommends chromium iproute2 ca-certificates \
        mesa-vulkan-drivers libvulkan1 \
    && rm -rf /var/lib/apt/lists/*
