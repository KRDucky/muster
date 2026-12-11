# syntax=docker/dockerfile:1
# The Muster server image: muster-server and muster-indexer, with the
# mediasoup media worker built in (it runs inside the server process).
# Build from server/: docker build -t muster-server .
# The binaries alone (for the bare-metal tarballs):
#   docker buildx build --target binaries --output type=local,dest=out .

FROM rust:1-bookworm AS build
# mediasoup-sys builds its C++ worker with meson and ninja, installed by its
# build script through pip, and formats generated code with rustfmt.
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends python3-pip python3-venv \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
# rust-toolchain.toml pins the compiler; rustup installs it here.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked --bins \
    && install -m 0755 target/release/muster-server target/release/muster-indexer /usr/local/bin/

# Debian 12's glibc (2.36) is the oldest the binaries run on.
FROM scratch AS binaries
COPY --from=build /usr/local/bin/muster-server /usr/local/bin/muster-indexer /

FROM debian:bookworm-slim
LABEL org.opencontainers.image.source=https://github.com/KRDucky/muster \
      org.opencontainers.image.description="Muster server, with voice and video (mediasoup) built in" \
      org.opencontainers.image.licenses=MIT
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /var/lib/muster muster \
    && install -d -o muster -g muster /var/lib/muster /var/lib/muster/media
COPY --from=build /usr/local/bin/muster-server /usr/local/bin/muster-indexer /usr/local/bin/
USER muster
WORKDIR /var/lib/muster
ENV MUSTER_STORAGE_ROOT=/var/lib/muster/media
EXPOSE 8781 40000-40999/udp
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s \
    CMD curl -fsS "http://${MUSTER_BIND:-127.0.0.1:8781}/health/live" || exit 1
ENTRYPOINT ["muster-server"]
