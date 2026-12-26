#!/bin/sh
# Checks outils/circuit/machine-lock.sh in a temporary folder: take, give,
# a lock held past its limit is taken over, a fresh one is not (also when
# read by the older script), and older owner lines still work (#218).
set -eu
here=$(cd "$(dirname "$0")/../.." && pwd)
lock_sh="$here/outils/circuit/machine-lock.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export LOCK_DIR="$tmp/lock" LOCK_POLL=1
# Never touch the real compile cache (take restarts sccache when it is set).
unset RUSTC_WRAPPER
fail() { echo "FAIL: $*"; exit 1; }
now=$(date +%s)
lock_with() { rm -rf "$LOCK_DIR"; mkdir "$LOCK_DIR"; printf '%s' "$1" > "$LOCK_DIR/owner"; [ -z "${2:-}" ] || printf '%s' "$2" > "$LOCK_DIR/max"; }
must_wait() { if WAIT_MAX=0 sh "$lock_sh" take "$1" > "$tmp/out"; then fail "$2"; fi; grep -q "still busy" "$tmp/out" || fail "$2 (no busy message)"; }
must_take() { sh "$lock_sh" take "$1" | grep -q "taken over" || fail "$2"; grep -q "^$1|" "$LOCK_DIR/owner" || fail "$2 (owner)"; }

# Take and give.
sh "$lock_sh" take "job A" 70 > /dev/null || fail "take on a free machine"
grep -qE '^job A\|[0-9]+$' "$LOCK_DIR/owner" || fail "owner line: $(cat "$LOCK_DIR/owner")"
[ "$(cat "$LOCK_DIR/max")" = 70 ] || fail "max file"
# The older script reads the LAST field of owner as the start time (#218).
start=$(sed 's/.*|//' "$LOCK_DIR/owner")
[ $(( now - start )) -lt 60 ] && [ $(( start - now )) -lt 60 ] || fail "last owner field is not the start time"
sh "$lock_sh" give "job B" | grep -q "someone else" || fail "give by another job"
[ -d "$LOCK_DIR" ] || fail "lock removed by another job"
sh "$lock_sh" give "job A" > /dev/null
[ ! -d "$LOCK_DIR" ] || fail "give left the lock"

# Duration in the max file.
lock_with "busy job|$(( now - 43 * 60 ))" 130; must_wait "job C" "fresh lock (43 min of 130) taken over"
lock_with "old job|$(( now - 3 * 3600 ))" 130;  must_take "job D" "stale lock (3 h of 130 min) not taken over"
# "<who>|<start>|<max>" written between #215 and #218.
lock_with "busy job|$(( now - 43 * 60 ))|130"; must_wait "job E" "fresh 3-field lock taken over"
lock_with "old job|$(( now - 3 * 3600 ))|130";  must_take "job F" "stale 3-field lock not taken over"
# Older owner line without a duration: 6 h rule.
lock_with "legacy|$(( now - 3600 ))";     must_wait "job G" "legacy fresh lock taken over"
lock_with "legacy|$(( now - 7 * 3600 ))"; must_take "job H" "legacy stale lock not taken over"

# No owner line: the job stopped between mkdir and writing its name.
rm -rf "$LOCK_DIR"; mkdir "$LOCK_DIR"; must_wait "job I" "fresh lock without a name taken over"
rm -rf "$LOCK_DIR"; mkdir "$LOCK_DIR"; touch -d "@$(( now - 600 ))" "$LOCK_DIR"
must_take "job J" "lock without a name (10 min) not taken over"

# The lock folder cannot be made (parent missing): fails at the wait limit.
if LOCK_DIR="$tmp/missing/lock" WAIT_MAX=0 sh "$lock_sh" take "job L" > "$tmp/out"; then fail "lock taken in a missing folder"; fi
grep -q "cannot create" "$tmp/out" || fail "no message for a lock folder that cannot be made"

echo "machine-lock.sh: all checks passed"
