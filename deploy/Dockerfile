# The hub for agents on other machines, and `kepler mcp` for an agent. README.md says how to run it.
# Build it from the root of the repo: docker build -f deploy/Dockerfile -t kepler-hub .

FROM rust:1.100.0-trixie@sha256:e84068000361bf3d4a5ba2b7647f62893528b1eb9f847d7a23b493f5ce8ea254 AS build
# CMake builds the physics engine.
RUN apt-get update && apt-get install -y --no-install-recommends cmake
# The image has this one. Without the variable, rustup would install the parts for developers too.
ENV RUSTUP_TOOLCHAIN=1.100.0
WORKDIR /kepler
COPY . .
RUN cargo build --release --locked --package kepler

# No shell and no package manager, and the user isn't root.
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd
COPY --from=build /kepler/target/release/kepler /usr/local/bin/kepler
# For an agent. The rest of the file system can be read-only.
ENV XDG_STATE_HOME=/tmp
ENTRYPOINT ["/usr/local/bin/kepler"]
CMD ["hub", "--help"]
