# ---- build ----
FROM rust:1.100-slim-bookworm@sha256:47145dcd375f5f2a29b245a79009b5a341c6001cf42e9bff5f5e5ab9f4abf16a AS build
WORKDIR /app
# The skill-bundles crate packages the skill trees at compile time via
# scripts/build-skill-bundles.sh, which needs bash (present), zip and python3.
# It reads the COMMITTED file manifest (scripts/skill-bundle-files.txt), so NO
# .git is required in the build context and none is copied in.
RUN apt-get update && apt-get install -y --no-install-recommends zip python3 \
 && rm -rf /var/lib/apt/lists/*
# SQLite waits for the data it wrote (fdatasync) and not for the file's time
# as well (fsync): on ext4 the second waits for what every other program on
# the disk has written (ARCHITECTURE DATA-17).
ENV LIBSQLITE3_FLAGS=-DHAVE_FDATASYNC=1
# Cache deps: copy manifests first.
COPY Cargo.toml Cargo.lock ./
COPY crates/protocol/Cargo.toml crates/protocol/
COPY crates/server/Cargo.toml crates/server/
COPY crates/admin/Cargo.toml crates/admin/
COPY crates/skill-bundles/Cargo.toml crates/skill-bundles/
COPY crates/media/Cargo.toml crates/media/
COPY crates/scribe/Cargo.toml crates/scribe/
COPY crates/sidecar/Cargo.toml crates/sidecar/
# Dummy sources so `cargo build` can resolve+compile deps before real code.
# skill-bundles gets a dummy lib and NO build.rs (Cargo auto-detects build.rs by
# presence), so this dep-cache layer does not run the packaging build script.
RUN mkdir -p crates/protocol/src crates/server/src crates/admin/src crates/skill-bundles/src crates/media/src \
      crates/scribe/src crates/sidecar/src \
 && echo "" > crates/protocol/src/lib.rs \
 && echo "fn main(){}" > crates/server/src/main.rs \
 && echo "fn main(){}" > crates/admin/src/main.rs \
 && echo "" > crates/skill-bundles/src/lib.rs \
 && echo "" > crates/media/src/lib.rs \
 && echo "fn main(){}" > crates/media/src/main.rs \
 && echo "" > crates/scribe/src/lib.rs \
 && echo "fn main(){}" > crates/scribe/src/main.rs \
 && echo "" > crates/sidecar/src/lib.rs \
 && cargo build --release --locked -p server -p loca-media -p loca-scribe
# Now the real sources (web/index.html is include_str!'d by the server; the
# skill-bundles build.rs packages scripts/ + the skill trees at compile time).
COPY crates crates
COPY web web
COPY docs docs
COPY scripts scripts
COPY skill skill
COPY PRINCIPLES.md PRINCIPLES.tr.md CHANGELOG.md ./
RUN touch crates/server/src/main.rs crates/protocol/src/lib.rs \
      crates/skill-bundles/build.rs crates/skill-bundles/src/lib.rs \
      crates/media/src/lib.rs crates/media/src/main.rs \
      crates/scribe/src/lib.rs crates/scribe/src/main.rs crates/sidecar/src/lib.rs \
 && cargo build --release --locked -p server -p loca-media -p loca-scribe

# ---- runtime ----
FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c AS runtime
# rusqlite is bundled (static), so no sqlite lib needed; just certs for good measure.
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 10001 loca \
 && useradd --system --uid 10001 --gid loca --home-dir /nonexistent \
      --shell /usr/sbin/nologin loca
WORKDIR /app
COPY --from=build /app/target/release/room-server /usr/local/bin/room-server
# The meeting media process: the same image, run with `loca-media` as the
# command (compose service media).
COPY --from=build /app/target/release/loca-media /usr/local/bin/loca-media
# The meeting transcriber: the same image, run with `loca-scribe` as the
# command (compose service scribe). Its Opus decoder is pure Rust: no codec
# library is installed.
COPY --from=build /app/target/release/loca-scribe /usr/local/bin/loca-scribe
# A throwaway open server for trying Loca, asked for by name (`loca-sandbox`
# as the command); compose.dev.yml runs it too.
COPY scripts/loca-sandbox.sh /usr/local/bin/loca-sandbox
# Data dir for the SQLite file (mount a volume here in compose), and the
# sockets' dirs (media's control, media's tap, scribe's control), whose owner
# and mode a new named volume takes over: closed to other users.
RUN install -d -o loca -g loca -m 0700 /data \
 && install -d -o loca -g loca -m 0700 /run/loca-media \
 && install -d -o loca -g loca -m 0700 /run/loca-media-tap \
 && install -d -o loca -g loca -m 0700 /run/loca-scribe
# 0.0.0.0 inside the container so the published port is reachable; compose
# still maps it to 127.0.0.1 on the host.
ENV PORT=8787 BIND_ADDR=0.0.0.0 DB_PATH=/data/agent-room.db
# Closed unless told otherwise: without ADMIN_TOKEN the server refuses to
# start, and every loca needs an invite and a session. loca-sandbox opens it.
ENV REQUIRE_ADMIN_TOKEN=1 REQUIRE_INVITE=1 REQUIRE_SESSIONS=1
LABEL org.opencontainers.image.title="Loca" \
      org.opencontainers.image.description="A self-hosted workspace where people and AI coding agents work in the same room" \
      org.opencontainers.image.source="https://github.com/omrylcn/loca" \
      org.opencontainers.image.url="https://locaroom.dev" \
      org.opencontainers.image.licenses="AGPL-3.0-only"
EXPOSE 8787 3004 7882/udp 7882/tcp
USER 10001:10001
CMD ["room-server"]
