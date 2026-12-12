#!/bin/sh
# Checks outils/circuit/machine-lock.sh in a temporary folder: take, give,
# a lock held past its limit is taken over, a fresh one is not, and a lock
# written by the older script (no duration) still works.
set -eu
here=$(cd "$(dirname "$0")/../.." && pwd)
lock_sh="$here/outils/circuit/machine-lock.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export LOCK_DIR="$tmp/lock" LOCK_POLL=1
fail() { echo "FAIL: $*"; exit 1; }
now=$(date +%s)

sh "$lock_sh" take "job A" 70 > /dev/null || fail "take on a free machine"
grep -qE '^job A\|[0-9]+\|70$' "$LOCK_DIR/owner" || fail "owner line: $(cat "$LOCK_DIR/owner")"
sh "$lock_sh" give "job B" | grep -q "someone else" || fail "give by another job"
[ -d "$LOCK_DIR" ] || fail "lock removed by another job"
sh "$lock_sh" give "job A" > /dev/null
[ ! -d "$LOCK_DIR" ] || fail "give left the lock"

# Held 3 h with a 130 min limit: taken over.
mkdir "$LOCK_DIR"; printf 'old job|%s|130' $(( now - 3 * 3600 )) > "$LOCK_DIR/owner"
sh "$lock_sh" take "job C" | grep -q "taken over" || fail "stale lock not taken over"
grep -q '^job C|' "$LOCK_DIR/owner" || fail "owner after take-over"
rm -rf "$LOCK_DIR"

# Held 5 min with a 130 min limit: waited for, not taken.
mkdir "$LOCK_DIR"; printf 'busy job|%s|130' $(( now - 300 )) > "$LOCK_DIR/owner"
if WAIT_MAX=0 sh "$lock_sh" take "job D" > "$tmp/out"; then fail "fresh lock taken"; fi
grep -q "still busy" "$tmp/out" || fail "no busy message"
grep -q '^busy job|' "$LOCK_DIR/owner" || fail "fresh lock changed"
rm -rf "$LOCK_DIR"

# Older owner line without a duration: 6 h rule.
mkdir "$LOCK_DIR"; printf 'legacy|%s' $(( now - 7 * 3600 )) > "$LOCK_DIR/owner"
sh "$lock_sh" take "job E" | grep -q "taken over" || fail "legacy stale lock"
rm -rf "$LOCK_DIR"
mkdir "$LOCK_DIR"; printf 'legacy|%s' $(( now - 3600 )) > "$LOCK_DIR/owner"
if WAIT_MAX=0 sh "$lock_sh" take "job F" > /dev/null; then fail "legacy fresh lock taken"; fi

echo "machine-lock.sh: all checks passed"
