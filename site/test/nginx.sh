#!/usr/bin/env bash
# Builds the site image and tests nginx/site.conf against a stub upstream (stub-upstream.mjs).
# Needs Docker and the node:22-alpine image. The containers share one network namespace
# (no bridge network needed): the stub holds it, nginx and the test client join it.
#
#   bash site/test/nginx.sh            # from the repository root
#   BUILD_ARGS=--include-placeholders CHECK_ARGS=--allow-missing bash site/test/nginx.sh
set -euo pipefail
cd "$(dirname "$0")/.."            # site/
IMAGE=${IMAGE:-detomate-site:test}
STUB=dt-site-test-stub
SITE=dt-site-test-nginx

cleanup() { docker rm -f "$SITE" "$STUB" >/dev/null 2>&1 || true; }
trap cleanup EXIT
cleanup

docker build ${DOCKER_BUILD_FLAGS:-} -f Dockerfile \
  --build-arg "BUILD_ARGS=${BUILD_ARGS:-}" --build-arg "CHECK_ARGS=${CHECK_ARGS:-}" -t "$IMAGE" . >/dev/null
echo "built $IMAGE"

docker run -d --name "$STUB" --network none --read-only \
  -v "$PWD/test:/test:ro" node:22-alpine node /test/stub-upstream.mjs >/dev/null
docker run -d --name "$SITE" --network "container:$STUB" \
  --read-only --tmpfs /tmp --cap-drop ALL --security-opt no-new-privileges:true \
  -v "$PWD/test/upstream.test.conf:/etc/nginx/detomate/upstream.conf:ro" "$IMAGE" >/dev/null

for _ in $(seq 1 40); do
  [ "$(docker inspect -f '{{.State.Health.Status}}' "$SITE")" = healthy ] && break
  sleep 1
done
echo "container user:      $(docker exec "$SITE" id -u):$(docker exec "$SITE" id -g) (expect non-zero)"
echo "root fs read-only:   $(docker inspect -f '{{.HostConfig.ReadonlyRootfs}}' "$SITE")"
echo "health:              $(docker inspect -f '{{.State.Health.Status}}' "$SITE")"
[ "$(docker inspect -f '{{.State.Health.Status}}' "$SITE")" = healthy ] || { docker logs "$SITE"; exit 1; }
[ "$(docker exec "$SITE" id -u)" != 0 ] || { echo "runs as root"; exit 1; }

docker run --rm --network "container:$STUB" -v "$PWD/test:/test:ro" node:22-alpine node /test/nginx.test.mjs
echo "nginx error log:"; docker logs "$SITE" 2>&1 | grep -E '\[(error|crit|emerg|alert)\]' | sed 's/^/  /' || echo "  (no errors)"
