#!/usr/bin/env bash
# Build and smoke-test the VaultLite Docker image.
#
# Environment:
#   VAULTLITE_DOCKER_IMAGE  Image tag to build and test (default: vaultlite:local)
#   SKIP_DOCKER_BUILD=1     Skip docker build and test the existing image tag
set -euo pipefail

IMAGE="${VAULTLITE_DOCKER_IMAGE:-vaultlite:local}"
SKIP_BUILD="${SKIP_DOCKER_BUILD:-0}"

usage() {
  cat <<'EOF'
Usage: scripts/docker-smoke.sh [--no-build]

Build (unless --no-build or SKIP_DOCKER_BUILD=1) and smoke-test the VaultLite
container image.

Environment:
  VAULTLITE_DOCKER_IMAGE  Image tag to build and test (default: vaultlite:local)
  SKIP_DOCKER_BUILD=1     Skip docker build and test the existing image tag
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --no-build)
      SKIP_BUILD=1
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "docker-smoke: unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
  shift
done

if ! command -v docker >/dev/null 2>&1; then
  echo "docker-smoke: docker is required" >&2
  exit 1
fi
if ! command -v curl >/dev/null 2>&1; then
  echo "docker-smoke: curl is required" >&2
  exit 1
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TMP_ROOT=""
CONTAINER_ID=""

cleanup() {
  cleanup_status=$?
  set +e
  if [ "$cleanup_status" -ne 0 ] && [ -n "$CONTAINER_ID" ]; then
    echo "docker-smoke: container logs:" >&2
    docker logs "$CONTAINER_ID" >&2
    echo "docker-smoke: end container logs" >&2
  fi
  if [ -n "$CONTAINER_ID" ]; then
    docker rm -f "$CONTAINER_ID" >/dev/null 2>&1
  fi
  if [ -n "$TMP_ROOT" ] && [ -d "$TMP_ROOT" ]; then
    rm -rf -- "$TMP_ROOT"
  fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if [ "$SKIP_BUILD" != "1" ]; then
  echo "docker-smoke: building $IMAGE from $ROOT"
  (cd "$ROOT" && docker build -t "$IMAGE" .)
else
  echo "docker-smoke: reusing image $IMAGE"
fi

TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/vaultlite-docker-smoke.XXXXXX")"
VAULT_DIR="$TMP_ROOT/vault"
CONFIG_DIR="$TMP_ROOT/config"
mkdir -p "$VAULT_DIR/.obsidian" "$CONFIG_DIR"
printf '{}\n' > "$VAULT_DIR/.obsidian/app.json"
printf '# Home\n\nDocker smoke test homepage.\n' > "$VAULT_DIR/Home.md"

# The image runs as a non-root user, so make the mounted fixtures accessible.
chmod 755 "$TMP_ROOT"
chmod -R a+rX "$VAULT_DIR"
chmod 0777 "$CONFIG_DIR"

echo "docker-smoke: starting container"
CONTAINER_ID="$(docker run --detach \
  --publish 127.0.0.1::8080 \
  --env VAULTLITE_CONFIG_DIR=/config \
  --volume "$VAULT_DIR:/vault:ro" \
  --volume "$CONFIG_DIR:/config" \
  "$IMAGE" \
  --vault /vault --port 8080 --lan --no-open --read-only)"
if [ -z "$CONTAINER_ID" ]; then
  echo "docker-smoke: docker run did not return a container id" >&2
  exit 1
fi

PORT_MAPPING="$(docker port "$CONTAINER_ID" 8080/tcp | head -n 1)"
HOST_PORT="${PORT_MAPPING##*:}"
if ! [[ "$HOST_PORT" =~ ^[0-9]+$ ]]; then
  echo "docker-smoke: unexpected port mapping: $PORT_MAPPING" >&2
  exit 1
fi
BASE_URL="http://127.0.0.1:$HOST_PORT"

ready=0
for ((attempt = 1; attempt <= 60; attempt++)); do
  if curl --fail --silent --max-time 2 "$BASE_URL/network-info" \
    > "$TMP_ROOT/network-info.json" 2>/dev/null; then
    ready=1
    break
  fi
  sleep 0.5
done
if [ "$ready" -ne 1 ]; then
  echo "docker-smoke: container did not become ready at $BASE_URL" >&2
  exit 1
fi
echo "docker-smoke: container ready on $BASE_URL"

if ! grep -Eq '"localUrl"[[:space:]]*:[[:space:]]*"http://127\.0\.0\.1:8080/"' "$TMP_ROOT/network-info.json"; then
  echo "docker-smoke: /network-info did not report the expected localUrl" >&2
  cat "$TMP_ROOT/network-info.json" >&2
  exit 1
fi
if ! grep -Eq '"readOnly"[[:space:]]*:[[:space:]]*true' "$TMP_ROOT/network-info.json"; then
  echo "docker-smoke: /network-info did not report readOnly=true" >&2
  cat "$TMP_ROOT/network-info.json" >&2
  exit 1
fi

curl --fail --silent --max-time 5 "$BASE_URL/" > "$TMP_ROOT/index.html"
curl --fail --silent --max-time 5 "$BASE_URL/note/Home%2Emd" > "$TMP_ROOT/home.html"
if ! grep -Fq 'Docker smoke test homepage.' "$TMP_ROOT/home.html"; then
  echo "docker-smoke: /note/Home%2Emd did not contain expected Home content" >&2
  exit 1
fi

write_status="$(curl --silent --max-time 5 --output "$TMP_ROOT/write-response.txt" \
  --write-out '%{http_code}' --request POST --header 'Content-Type: text/plain' \
  --data 'blocked by docker smoke test' "$BASE_URL/api/note/Home%2Emd")"
if [ "$write_status" != "403" ]; then
  echo "docker-smoke: POST /api/note/Home%2Emd returned $write_status, expected 403" >&2
  exit 1
fi

echo "docker-smoke: passed"
