#!/usr/bin/env bash
# On a GitHub runner: let Docker take Docker Hub images from Google's official cache first.
#
# The daemon's other settings stay, and a cache miss still goes to Docker Hub.
# The digests in the Dockerfile keep the base images' identity.
set -euo pipefail

[ "${GITHUB_ACTIONS:-}" = true ] || { echo "docker-hub-mirror: only for a GitHub runner" >&2; exit 2; }
config=$(mktemp)
settings='{}'
if sudo test -f /etc/docker/daemon.json; then
  settings=$(sudo cat /etc/docker/daemon.json)
fi
jq '. + {"registry-mirrors": (["https://mirror.gcr.io"] + (."registry-mirrors" // []) | unique)}' \
  <<<"$settings" > "$config"
sudo install -m 0644 "$config" /etc/docker/daemon.json
sudo systemctl restart docker
docker info --format '{{json .RegistryConfig.Mirrors}}'
