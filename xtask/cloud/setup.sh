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

step "system packages"
# The headers of ALSA, as every build of the workspace has rodio. Ninja, for the wasm build of
# Jolt.
packages=(libasound2-dev ninja-build)
if [[ $kind == present ]]; then
    # Software Vulkan (lavapipe), and the libraries that winit loads.
    packages+=(mesa-vulkan-drivers libvulkan1 libwayland-client0 libxkbcommon-x11-0 libx11-xcb1)
fi
apt-get update -qq
DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends "${packages[@]}" >/dev/null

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

# Builds what the gate needs, the most useful part first. The cloud drops everything if this takes
# too long, so a part that would run over is cut off. Cargo keeps what it finished, and a session
# builds the rest when it needs it.
limit=${KEPLER_SETUP_SECONDS:-240}
warm() {
    local left=$((limit - SECONDS))
    if ((left < 5)); then
        step "no time left for: cargo $*"
        return
    fi
    step "cargo $*"
    (cd "$root" && timeout "$left" cargo "$@") || step "not finished: cargo $*"
}
warm test --workspace --locked --no-run --quiet
warm xtask tools
warm clippy --workspace --all-targets --locked --quiet
warm xtask hash-compare
warm test -p kepler-grader --features wasm --locked --no-run --quiet
warm clippy -p kepler-script -p kepler-grader --features kepler-script/wasm,kepler-grader/wasm --all-targets --locked --quiet

step "done"
du -sh "$home" | cut -f1
