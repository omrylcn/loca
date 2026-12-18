# ---- build ----
FROM rust:1.100-slim-bookworm@sha256:e7e97f5b70b6b2ddad4aa07a235d2cf56863618ea254483aebf9e93fbac6f3bc AS build
WORKDIR /app
# The skill-bundles crate packages the skill trees at compile time via
# scripts/build-skill-bundles.sh, which needs bash (present), zip and python3.
# It reads the COMMITTED file manifest (scripts/skill-bundle-files.txt), so NO
# .git is required in the build context and none is copied in.
RUN apt-get update && apt-get install -y --no-install-recommends zip python3 \
 && rm -rf /var/lib/apt/lists/*
# Cache deps: copy manifests first.
COPY Cargo.toml Cargo.lock ./
COPY crates/protocol/Cargo.toml crates/protocol/
COPY crates/server/Cargo.toml crates/server/
COPY crates/admin/Cargo.toml crates/admin/
COPY crates/skill-bundles/Cargo.toml crates/skill-bundles/
# Dummy sources so `cargo build` can resolve+compile deps before real code.
# skill-bundles gets a dummy lib and NO build.rs (Cargo auto-detects build.rs by
# presence), so this dep-cache layer does not run the packaging build script.
RUN mkdir -p crates/protocol/src crates/server/src crates/admin/src crates/skill-bundles/src \
 && echo "" > crates/protocol/src/lib.rs \
 && echo "fn main(){}" > crates/server/src/main.rs \
 && echo "fn main(){}" > crates/admin/src/main.rs \
 && echo "" > crates/skill-bundles/src/lib.rs \
 && cargo build --release --locked -p server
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
 && cargo build --release --locked -p server

# ---- runtime ----
FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e AS runtime
# rusqlite is bundled (static), so no sqlite lib needed; just certs for good measure.
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 10001 loca \
 && useradd --system --uid 10001 --gid loca --home-dir /nonexistent \
      --shell /usr/sbin/nologin loca
WORKDIR /app
COPY --from=build /app/target/release/room-server /usr/local/bin/room-server
# Data dir for the SQLite file (mount a volume here in compose).
RUN install -d -o loca -g loca -m 0700 /data
# 0.0.0.0 inside the container so the published port is reachable; compose
# still maps it to 127.0.0.1 on the host.
ENV PORT=8787 BIND_ADDR=0.0.0.0 DB_PATH=/data/agent-room.db
EXPOSE 8787 3004
USER 10001:10001
CMD ["room-server"]
