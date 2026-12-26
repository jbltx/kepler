#!/usr/bin/env bash
# Prepares a Claude cloud environment, so that a session starts with warm builds.
#   setup.sh sim      simulation: Jolt, the script host, wasm32
#   setup.sh present  the same, plus what wgpu and egui need
#
# The cloud keeps the disk only if this ends within about five minutes. It keeps files, not
# exported variables. The checkout is new in each session, so nothing useful may live in it.
set -euo pipefail

kind=${1:?usage: setup.sh sim|present}
root=$(cd "$(dirname "$0")/../.." && pwd)
home=${KEPLER_HOME:-/opt/kepler}
SECONDS=0
step() { echo "== ${SECONDS}s: $*"; }

if [[ $kind == present ]]; then
    step "system packages"
    # Software Vulkan (lavapipe), and the libraries that winit loads.
    apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends \
        mesa-vulkan-drivers libvulkan1 libwayland-client0 libxkbcommon-x11-0 libx11-xcb1 >/dev/null
fi

step "toolchain"
export RUSTUP_HOME=$home/rustup CARGO_HOME=$home/cargo
mkdir -p "$RUSTUP_HOME" "$CARGO_HOME"
if [[ ! -x $CARGO_HOME/bin/rustup ]]; then
    curl -fsSL --retry 3 https://static.rust-lang.org/rustup/rustup-init.sh |
        sh -s -- -y --quiet --no-modify-path --profile minimal --default-toolchain none
fi
export PATH=$CARGO_HOME/bin:$PATH
(cd "$root" && rustup toolchain install)

# Cargo reads this for every folder below `/`. So all checkouts share one warm build.
mkdir -p /.cargo
cat >/.cargo/config.toml <<EOF
[build]
target-dir = "$home/target"
EOF
# Found before any Rust the image has, without help from a shell profile.
for tool in cargo rustc rustup rustfmt cargo-fmt cargo-clippy clippy-driver rustdoc; do
    cat >"/usr/local/bin/$tool" <<EOF
#!/bin/sh
export RUSTUP_HOME=$RUSTUP_HOME CARGO_HOME=$CARGO_HOME
exec $CARGO_HOME/bin/$tool "\$@"
EOF
    chmod +x "/usr/local/bin/$tool"
done

step "gate"
# The gate builds everything a worker needs, and shows that this machine works. If `main` is red,
# the environment is still useful.
(cd "$root" && cargo xtask gate) || echo "the gate failed: see above"

step "done"
du -sh "$home" | cut -f1
if ((SECONDS > 270)); then
    echo "warning: this took ${SECONDS}s. The cloud may not keep it: the limit is about 300s"
fi
