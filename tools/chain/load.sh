#!/usr/bin/env bash
# Load check (stage 5 of the test chain, see tools/chain/README.md).
#
# Starts one veldrad on a big catalogue (built beforehand by the ignored test
# fill_catalogue_for_load_check, ~100,000 listings), on the chain's private
# network, then measures through the local API what a user feels: start-up
# time, search times (first page, text, category, filters, deep page), 50
# people opening listings at the same time and the service's memory. Fails over the limits below.
#
# Usage: tools/chain/load.sh <folder with veldrad and veldra-e2e> <catalogue.sqlite3>
# Limits (environment): LOAD_MAX_P95_MS (default 2000), LOAD_MAX_MEM_MB
# (default 700), LOAD_MAX_START_S (default 300), LOAD_MIN_LISTINGS (default
# 90000: the catalogue must really be loaded).
BIN="${1:?folder with the veldrad and veldra-e2e binaries}"
DB="${2:?catalogue file built by fill_catalogue_for_load_check}"
MAX_P95="${LOAD_MAX_P95_MS:-2000}"
MAX_MEM="${LOAD_MAX_MEM_MB:-700}"
MAX_START="${LOAD_MAX_START_S:-300}"
MIN_LISTINGS="${LOAD_MIN_LISTINGS:-90000}"
# shellcheck source=tools/chain/lib.sh
. "$(dirname "$0")/lib.sh"
lab_up

for f in "$DB" "$DB-wal" "$DB-shm"; do
    [ -e "$f" ] && cp "$f" "$(node_data 1)/catalogue.sqlite3${f#"$DB"}"
done
start=$SECONDS
start_node 1 --memory 1500m
if e2e 1 wait-ready "$MAX_START"; then
    ok "service ready in $((SECONDS - start)) s"
else
    fail "service not ready after $MAX_START s"; finish "Load"
fi
total="$(e2e 1 api POST /v1/catalogue/search '{"query":"","sort":"recent","offset":0,"limit":1}' | jq .total)"
if [ "$total" -ge "$MIN_LISTINGS" ]; then
    ok "catalogue: $total listings"
else
    fail "catalogue: $total listings (expected at least $MIN_LISTINGS)"; finish "Load"
fi

bench() {
    local name="$1" query="$2" r p95
    r="$(e2e 1 bench 20 POST /v1/catalogue/search "$query")" || { fail "$name: search error"; return; }
    p95="$(echo "$r" | jq .p95_ms)"
    if [ "${p95%.*}" -le "$MAX_P95" ]; then ok "$name: $r"; else fail "$name: $r (limit p95 $MAX_P95 ms)"; fi
}
bench "first page (recent)" '{"query":"","sort":"recent","offset":0,"limit":60}'
bench "text, one word" '{"query":"lumière","sort":"recent","offset":0,"limit":60}'
bench "text, two words" '{"query":"silver river","sort":"recent","offset":0,"limit":60}'
bench "text, no result" '{"query":"zzzqqqxxx","sort":"recent","offset":0,"limit":60}'
bench "category" '{"category":"film","query":"","sort":"recent","offset":0,"limit":60}'
bench "years + title sort" '{"query":"","year_min":1980,"year_max":1999,"sort":"titre","offset":0,"limit":60}'
bench "one empty year + title sort" '{"query":"","year_min":1901,"year_max":1901,"sort":"titre","offset":0,"limit":60}'
bench "deep page" '{"query":"","sort":"recent","offset":6000,"limit":60}'
bench "size sort" '{"query":"","sort":"taille","offset":0,"limit":60}'

# Many people opening listings at once (#257): never a "busy" refusal, first
# with a quiet catalogue, then while something else holds the database, as the
# import and the index build do.
crowd() {
    local name="$1" r
    r="$(e2e 1 crowd 50 15)" || { fail "$name: error"; return; }
    if echo "$r" | jq -e --argjson max "$MAX_P95" '.errors == 0 and .opened >= 100 and .p95_ms <= $max' >/dev/null; then
        ok "$name: $r"
    else
        fail "$name: $r (no error allowed, limit p95 $MAX_P95 ms)"
    fi
}
crowd "50 people opening listings"
$SUDO python3 - "$(node_data 1)/catalogue.sqlite3" <<'PY' &
import sqlite3, sys, time
db = sqlite3.connect(sys.argv[1], timeout=60, isolation_level=None)
end = time.time() + 20
while time.time() < end:
    db.execute("BEGIN IMMEDIATE")
    time.sleep(6)
    db.execute("ROLLBACK")
    time.sleep(0.05)
PY
holder=$!
sleep 1
crowd "50 people opening listings, database held by a writer"
wait "$holder" || fail "the writer of the check stopped early"

mem_bytes="$(e2e 1 api GET /v1/status | jq .memory_bytes)"
mem_mb=$((mem_bytes / 1024 / 1024))
log "Container: $(docker stats --no-stream --format '{{.MemUsage}}' node1)"
if [ "$mem_mb" -le "$MAX_MEM" ]; then
    ok "service memory $mem_mb MB"
else
    fail "service memory $mem_mb MB (limit $MAX_MEM MB)"
fi
# People who never pause, everywhere in the catalogue (#260): it may take a
# few seconds, but nothing is refused. After the memory check: the long reads
# map the database, which counts as memory of the service.
flood="$(e2e 1 flood 100 15)" || flood=""
if echo "$flood" | jq -e 'length > 0 and all(.[]; .errors == 0)' >/dev/null; then
    ok "100 people browsing without a pause: $flood"
else
    fail "100 people browsing without a pause: $flood (no error allowed)"
fi
finish "Load"
