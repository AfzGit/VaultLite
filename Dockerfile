# Multi-stage build for VaultLite.
# Build context: repository root. The default build includes the eframe desktop
# launcher dependencies; the container runs the CLI server mode.

FROM rust:1.87.0-bookworm AS builder

# Native libraries required by eframe/winit (X11/GL) on Linux.
# Mirrors the Linux build dependencies used by the release workflow.
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        pkg-config \
        libxkbcommon-dev \
        libwayland-dev \
        libx11-dev \
        libxcb1-dev \
        libxcb-render0-dev \
        libxcb-shape0-dev \
        libxcb-xfixes0-dev \
        libgl1-mesa-dev \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /build

COPY Cargo.toml Cargo.lock ./
COPY .cargo ./.cargo
COPY src ./src

RUN cargo build --release --locked

FROM debian:bookworm-slim AS runtime

ARG VAULTLITE_UID=10001
ARG VAULTLITE_GID=10001

# ldd shows the release binary links only glibc, libgcc_s, and libm, which
# debian:bookworm-slim already provides. Eframe's X11/GL libraries are opened
# lazily by the desktop launcher only; the container runs the headless server.
RUN groupadd --gid "${VAULTLITE_GID}" vaultlite \
    && useradd --uid "${VAULTLITE_UID}" --gid vaultlite --home-dir /config --no-create-home --shell /usr/sbin/nologin vaultlite \
    && install -d -o vaultlite -g vaultlite /vault /config

COPY --from=builder /build/target/release/vaultlite /usr/local/bin/vaultlite

LABEL org.opencontainers.image.title="VaultLite" \
      org.opencontainers.image.description="A tiny local web browser for Obsidian vaults" \
      org.opencontainers.image.licenses="MIT"

ENV HOME=/config \
    VAULTLITE_CONFIG_DIR=/config

WORKDIR /vault

EXPOSE 8080

# Secure viewer default: no --allow-remote-write and no --read-only. Connections
# arriving through a published Docker port appear non-loopback to the server,
# so editing stays disabled unless --allow-remote-write is explicitly added.
CMD ["--vault", "/vault", "--port", "8080", "--lan", "--no-open"]

STOPSIGNAL SIGTERM

USER vaultlite

ENTRYPOINT ["/usr/local/bin/vaultlite"]
