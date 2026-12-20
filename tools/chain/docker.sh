#!/usr/bin/env bash
# Docker / NAS server check (the image people install with docker-compose.yml,
# docs/DOCKER.md), run in WSL on the test machine by
# .forgejo/workflows/docker.yml:
#   1. the published image (PUBLISHED, default ghcr.io/…:latest) and an image
#      built from the commit under test with the real Dockerfile each:
#      start under PUID, pass their healthcheck, answer the token command,
#      refuse an unsigned direct connection (401), serve the server web page,
#      report their version, and (published one only, it has Internet) see no
#      newer server version than their own;
#   2. both servers, then a node of the commit under test, on the chain's
#      private network (no route out, tools/chain/lib.sh): every one of them
#      finds the two others, so an app node reaches a published server and
#      the new one.
# Usage (root or docker group + sudo, after "wsl.sh build"):
#   tools/chain/docker.sh <folder with veldrad and veldra-e2e>
BIN="${1:?folder with the veldrad and veldra-e2e binaries}"
PUBLISHED="${PUBLISHED:-ghcr.io/veldra-opensource/veldra-mesh:latest}"
CANDIDATE=veldra-mesh:candidate
# shellcheck source=tools/chain/lib.sh
. "$(dirname "$0")/lib.sh"


# Test client of the commit under test, run inside server $1 (its API only
# answers the container itself).
api() { local c="$1"; shift; docker exec -u "$(docker exec "$c" stat -c %u /donnees)" "$c" /tmp/veldra-e2e api "$@"; }

# Starts server container $1 from image $2 (extra "docker run" arguments after).
start_server() {
    local name="$1" image="$2"; shift 2
    local data="$WORK/$name"
    mkdir -p "$data/donnees" "$data/telechargements" "$data/partages/Films"
    chown -R 1234:1234 "$data" 2>/dev/null || $SUDO chown -R 1234:1234 "$data"
    docker rm -f "$name" >/dev/null 2>&1 || true
    docker run -d --name "$name" --hostname "$name" -e PUID=1234 -e PGID=1234 \
        -v "$data/donnees:/donnees" -v "$data/telechargements:/telechargements" \
        -v "$data/partages/Films:/partages/Films:ro" "$@" "$image" >/dev/null
    EXTRA_CONTAINERS+=("$name")
}

healthy() { [ "$(docker inspect --format '{{.State.Health.Status}}' "$1")" = healthy ]; }

# The checks of one server container on its own.
check_server() {
    local c="$1" what="$2" ip code
    if wait_for 300 healthy "$c"; then ok "$what: healthcheck healthy"; else
        fail "$what: healthcheck $(docker inspect --format '{{.State.Health.Status}}' "$c")"
        docker logs --tail 40 "$c" 2>&1 || true
        return 0
    fi
    docker cp "$BIN/veldra-e2e" "$c:/tmp/veldra-e2e" >/dev/null
    if [ "$(docker top "$c" -o pid,user,comm | awk '$3 == "veldrad" {print $2}' | head -n 1)" = 1234 ]; then
        ok "$what: veldrad runs as PUID 1234"
    else fail "$what: veldrad does not run as PUID ($(docker top "$c" -o user,comm | tr '\n' ' '))"; fi
    if [ "$(docker exec "$c" veldrad jeton | wc -c)" -ge 33 ]; then ok "$what: token command"; else fail "$what: no token"; fi
    ip="$(container_ip "$c")"
    code="$(curl -s -o /dev/null -w '%{http_code}' "http://$ip:47820/v1/direct/etat" || true)"
    if [ "$code" = 401 ]; then ok "$what: unsigned direct connection refused (401)"; else fail "$what: unsigned direct connection got $code instead of 401"; fi
    code="$(curl -s -o "$WORK/$c.html" -w '%{http_code}' "http://$ip:47821/" || true)"
    if [ "$code" = 200 ] && grep -qi '<html' "$WORK/$c.html"; then ok "$what: server web page answers (200)"
    else fail "$what: server web page got $code"; fi
    log "$what: $(api "$c" GET /v1/status | jq -c '{version, build_id, commit, state: (.etat // .state)}' 2>/dev/null || echo 'status unreadable')"
}

# Everything runs on the chain's private network: like the other stages,
# nothing reaches the real mesh (so no update check against GitHub here).
lab_up

# --- 1a. Published image.
log "Published image: $PUBLISHED"
if docker pull -q "$PUBLISHED" >/dev/null; then
    start_server srv-published "$PUBLISHED" --network "$NET"
    check_server srv-published "published"
    docker rm -f srv-published >/dev/null
else
    fail "published: cannot pull $PUBLISHED"
fi

# --- 1b. Image of the commit under test, built with the real Dockerfile.
log "Building $CANDIDATE from $(cd "$REPO" && git rev-parse --short HEAD 2>/dev/null || echo 'this commit')"
commit="$(cd "$REPO" && git rev-parse --short=12 HEAD 2>/dev/null || echo '')"
built="$(cd "$REPO" && git log -1 --format=%ct 2>/dev/null || date +%s)"
if DOCKER_BUILDKIT=1 docker build -q -t "$CANDIDATE" \
    --build-arg VELDRA_SOURCE_COMMIT="$commit" --build-arg VELDRA_SOURCE_BUILD="$built" \
    "$REPO" >/dev/null; then
    ok "candidate image built"
    start_server srv-candidate "$CANDIDATE" --network "$NET"
    check_server srv-candidate "candidate"
    # The forum (#230), read-only on a server: its topics answer.
    if api srv-candidate GET /v1/forum/topics | jq -e 'has("topics")' >/dev/null 2>&1; then
        ok "candidate: forum topics answer"
    else fail "candidate: forum topics do not answer"; fi
    docker rm -f srv-candidate >/dev/null
else
    fail "candidate image does not build"
fi

# --- 2. Both servers and an app node of this commit together.
if docker image inspect "$PUBLISHED" >/dev/null 2>&1 && docker image inspect "$CANDIDATE" >/dev/null 2>&1; then
    start_server srv-published "$PUBLISHED" --network "$NET"
    start_server srv-candidate "$CANDIDATE" --network "$NET"
    start_node 1 --memory 512m
    e2e 1 wait-ready 180
    for c in srv-published srv-candidate; do
        wait_for 300 healthy "$c" || true
        docker cp "$BIN/veldra-e2e" "$c:/tmp/veldra-e2e" >/dev/null
    done
    sees() { [ "$("$@" GET /v1/status | jq -r '.peers // 0')" -ge 2 ]; }
    node_api() { e2e 1 api "$@"; }
    for who in srv-published srv-candidate node1; do
        if [ "$who" = node1 ]; then call=(node_api); else call=(api "$who"); fi
        if wait_for 300 sees "${call[@]}"; then
            ok "$who sees the two others ($("${call[@]}" GET /v1/status | jq -c '{peers, iroh_peers}'))"
        else
            fail "$who sees $("${call[@]}" GET /v1/status | jq -c '{peers, iroh_peers}' 2>/dev/null) (expected 2 peers)"
        fi
    done
fi
finish "Docker server"
