#!/usr/bin/env bash
# Local update trial, Linux half (see README.md): the server update path and
# peer-to-peer distribution, in Docker containers on the private network of
# the test chain (tools/chain/lib.sh, nothing reaches the real mesh).
#
#   1. a fake GitHub (github.trial) serves a Release of build B (vX.Y.Z, the
#      kind every Veldra keeps and passes on; a server-only Release
#      serveur-vX.Y.Z is taken from GitHub only), made by the real publishing
#      scripts with a throwaway key;
#   2. node1 (build A, the real Docker launcher) finds B there, checks its
#      signature, installs it and restarts on it by itself;
#   3. node2 (build A) has no GitHub at all: it asks the other Veldra
#      ("pair" source), gets B from node1, checks it, installs it and
#      restarts on it;
#   4. node3 (build A) trusts the real publishing keys only, like a published
#      build: it refuses B.
#
# Usage (Linux with Docker, root or docker group + sudo for iptables):
#   tools/update-trial/p2p.sh <folder with veldrad and veldra-e2e of A> <veldrad of B> [<veldrad, published build>]
# A and B are trial builds of the same commit (cargo build --release
# --features veldrad/update-trial, B with VELDRA_TRIAL_BUILD higher than A).
# Without the third argument, step 4 is skipped.
BIN="${1:?folder with veldrad and veldra-e2e (trial build A)}"
B="${2:?veldrad of trial build B}"
REAL="${3:-}"
TRIAL_DIR="$(cd "$(dirname "$0")" && pwd)"
NODE_IMAGE="${NODE_IMAGE:-mirror.gcr.io/library/node:22-slim}"
# shellcheck source=tools/chain/lib.sh
. "$TRIAL_DIR/../chain/lib.sh"
lab_up

BUILD_A="$("$BIN/veldrad" build-id)"
BUILD_B="$("$B" build-id)"
[ "$BUILD_B" -gt "$BUILD_A" ] || { fail "B ($BUILD_B) is not newer than A ($BUILD_A)"; finish "Update trial"; }
log "A = $BUILD_A, B = $BUILD_B"

# --- 1. Trial Release and fake GitHub.
mkdir -p "$WORK/release"
(cd "$REPO" && node tools/update-trial/prepare.mjs app linux-x86_64 "$WORK/release" "$B" "$B") | tail -n 2
KEY="$(grep -E '^[0-9a-f]{64}$' "$WORK/release/trial-key.pub")"
docker pull -q "$NODE_IMAGE" >/dev/null
docker run -d --name github.trial --network "$NET" --network-alias github.trial \
    -e FAKE_GITHUB_URL=http://github.trial:8080 \
    -v "$WORK/release:/release:ro" -v "$TRIAL_DIR:/trial:ro" \
    "$NODE_IMAGE" node /trial/fake-github.mjs /release 8080 0.0.0.0 >/dev/null
EXTRA_CONTAINERS+=(github.trial)
ok "fake GitHub serves v9.9.9 (build $BUILD_B)"

build_of() { e2e "$1" api GET /v1/maj | jq -r '.build'; }
running() { [ "$(build_of "$1")" = "$2" ]; }
# A server installs on its own only at night: the "Install" click instead.
# $1 = node, $2 = expected source of the version ("github" or "pair").
installs() {
    local s
    s="$(e2e "$1" api GET /v1/maj)"
    if [ "$(jq -r '.state' <<<"$s")" = prete ]; then
        [ "$(jq -r '.via' <<<"$s")" = "$2" ] || { log "node$1 got it through $(jq -r '.via' <<<"$s")"; return 1; }
        e2e "$1" api POST /v1/maj/installer '{}' >/dev/null || true
        sleep 10
    elif [ "$2" = pair ]; then
        e2e "$1" api POST /v1/maj/verifier '{}' >/dev/null 2>&1 || true
    fi
    running "$1" "$BUILD_B"
}

# --- 2. node1: from the fake GitHub.
start_node 1 --memory 512m -e VELDRA_TRIAL_GITHUB=http://github.trial:8080 -e VELDRA_TRIAL_RELEASE_KEYS="$KEY"
start_node 2 --memory 512m -e VELDRA_TRIAL_RELEASE_KEYS="$KEY"
for n in 1 2; do e2e "$n" wait-ready 180; done
running 1 "$BUILD_A" && running 2 "$BUILD_A" || fail "the nodes do not start on A"
e2e 2 api PUT /v1/maj/source '{"source":"pair","auto":true}' >/dev/null
e2e 1 api PUT /v1/maj/source '{"source":"github","auto":true}' >/dev/null
if wait_for 300 installs 1 github; then
    ok "node1 took B from GitHub, installed it and restarted on it"
else
    fail "node1 still on $(build_of 1): $(e2e 1 api GET /v1/maj | jq -c '{state, message, via}')"
fi
if docker exec "node1" test -x /donnees/bin/veldrad.precedent; then ok "node1 kept A for « previous version »"; fi
docker logs github.trial 2>&1 | grep -q 'maj-linux-x86_64-veldrad' && ok "the binary came from the fake GitHub" \
    || fail "the fake GitHub never served the binary"

# --- 3. node2: from node1, peer to peer.
seen() { e2e 2 api GET /v1/status | jq -e '.peers >= 1'; }
wait_for 240 seen || fail "node2 never saw node1"
if wait_for 600 installs 2 pair; then
    ok "node2 took B from node1 (peer to peer), installed it and restarted on it"
else
    fail "node2 still on $(build_of 2): $(e2e 2 api GET /v1/maj | jq -c '{state, message, via, source}')"
fi
served="$(docker logs github.trial 2>&1 | grep -c 'maj-linux-x86_64-veldrad' || true)"
[ "$served" = 1 ] && ok "the fake GitHub served the binary once: node2 never asked it" \
    || fail "the fake GitHub served the binary $served times"

# --- 4. A published build refuses the trial Release.
if [ -n "$REAL" ]; then
    docker run -d --init --name node3 --hostname node3 --network "$NET" \
        -e VELDRA_TRIAL_GITHUB=http://github.trial:8080 -e VELDRA_TRIAL_RELEASE_KEYS="$KEY" \
        -v "$REAL:/usr/local/bin/veldrad:ro" "$IMAGE" >/dev/null
    NODES_STARTED+=(3)
    e2e 3 wait-ready 180
    real_build="$(build_of 3)"
    e2e 3 api PUT /v1/maj/source '{"source":"pair","auto":true}' >/dev/null
    seen3() { e2e 3 api GET /v1/status | jq -e '.peers >= 1'; }
    if wait_for 240 seen3; then
        ok "node3 sees $(e2e 3 api GET /v1/status | jq -r '.peers') peer(s)"
    else
        fail "node3 never saw a peer: step 4 proves nothing"
    fi
    refused() {
        e2e 3 api POST /v1/maj/verifier '{}' >/dev/null 2>&1 || true
        docker exec node3 grep -q 'update: listing of .* refused' /donnees/journal.log
    }
    if wait_for 300 refused; then
        ok "node3 was offered the trial Release and refused it: $(docker exec node3 grep -m1 'update: listing of' /donnees/journal.log)"
    else
        fail "node3 never refused the trial Release (was it offered?)"
    fi
    if running 3 "$real_build" && [ "$(e2e 3 api GET /v1/maj | jq -r '.pending')" = null ]; then
        ok "a published build ignores the trial Release (stays on $real_build)"
    else
        fail "a published build took the trial Release: $(e2e 3 api GET /v1/maj | jq -c '{build, state, pending}')"
    fi
fi

finish "Update trial"
