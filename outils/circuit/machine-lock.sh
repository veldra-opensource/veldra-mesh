#!/bin/sh
# Same lock as machine-lock.ps1, for the WSL runners of the Windows test
# machine: one heavy job at a time on the whole machine.
#   sh machine-lock.sh take "<who>" [max minutes]   ...   sh machine-lock.sh give "<who>"
# The lock expires on its own: `take` writes "<who>|<start>" in `owner` and
# the job's longest duration (its work, without the wait, + 10; 130 by default) in
# `max`; another `take` takes over a lock held longer than that. A job
# stopped by its timeout or cancelled may never run its final `give` step.
# `owner` keeps the start time as its LAST field, for the older copies of
# this script run by jobs testing an older commit (#218).
# LOCK_DIR overrides the lock folder and LOCK_POLL the wait between tries
# (tests: tools/ci/test-machine-lock.sh).
set -u
action=$1
who=$2
max=${3:-130}
lock=${LOCK_DIR:-/mnt/c/ci/machine-lock}
owner=$lock/owner
max_file=$lock/max
wait_max=${WAIT_MAX:-300}      # minutes
stale=$(( ${STALE_HOURS:-6} * 60 ))  # minutes, for a lock without a duration
# A lock folder with no owner line: its job stopped between mkdir and
# writing its name. Taken over after this many seconds.
nameless=${NAMELESS_SECONDS:-120}

# Only the Windows test machine (WSL included, /mnt/c) is shared: on a
# runner of its own (the Linux runner of the Forgejo host), no lock (#249).
if [ -z "${LOCK_DIR:-}" ] && [ ! -d /mnt/c/ci ]; then
    echo "Not on the shared test machine: no lock needed."
    exit 0
fi

if [ "$action" = give ]; then
    current=$(tr -d '\r' 2>/dev/null < "$owner" || true)
    case "$current" in
        "" | "$who|"*) rm -rf "$lock"; echo "Machine lock given back." ;;
        *) echo "Lock held by someone else ($current): left alone." ;;
    esac
    exit 0
fi

deadline=$(( $(date +%s) + wait_max * 60 ))
said=
while :; do
    if mkdir "$lock" 2>/dev/null; then
        if ! { printf '%s' "$max" > "$max_file" && printf '%s|%s' "$who" "$(date +%s)" > "$owner"; } 2>/dev/null; then
            # Never leave a lock without a name: give it back and try again.
            echo "Lock not written, trying again."
            rm -rf "$lock"
            sleep 5
            continue
        fi
        echo "Machine lock taken: $who"
        # Fresh sccache server for each job: one left by an earlier job can
        # keep a deleted work directory and fail every compile.
        if [ -n "${RUSTC_WRAPPER:-}" ] && [ -x "$RUSTC_WRAPPER" ]; then
            "$RUSTC_WRAPPER" --stop-server >/dev/null 2>&1 || true
            SCCACHE_ERROR_LOG=/tmp/sccache-errors.log SCCACHE_LOG=warn \
                "$RUSTC_WRAPPER" --start-server >/dev/null 2>&1 \
                && echo "sccache server restarted." || echo "sccache server did not start."
        fi
        exit 0
    fi
    current=$(tr -d '\r' 2>/dev/null < "$owner" || true)
    if [ -z "$current" ]; then
        # Given back meanwhile, or the folder cannot be made at all (no
        # /mnt/c/ci, no right to write): try again soon, within the wait limit.
        if ! created=$(stat -c %Y "$lock" 2>/dev/null); then
            if [ "$(date +%s)" -gt "$deadline" ]; then
                echo "Machine lock unavailable after $wait_max min: cannot create $lock."
                exit 1
            fi
            sleep 2
            continue
        fi
        if [ $(( $(date +%s) - created )) -gt "$nameless" ]; then
            echo "Stale lock (no owner, held $(( ($(date +%s) - created) / 60 )) min, limit $nameless s), taken over."
            rm -rf "$lock"
            continue
        fi
    fi
    # "<who>|<start>" with the duration in `max`; "<who>|<start>|<max>"
    # was written for a few days (#218) and is still read.
    limit=$( { tr -d '\r\n ' < "$max_file"; } 2>/dev/null || true)
    rest=${current#*|}
    since=${rest%%|*}
    case "$rest" in *'|'*) limit=${rest#*|} ;; esac
    case "$since" in '' | *[!0-9]*) since=$(stat -c %Y "$lock" 2>/dev/null || date +%s) ;; esac
    case "$limit" in '' | *[!0-9]*) limit=$stale ;; esac
    held=$(( $(date +%s) - since ))
    if [ "$held" -gt $(( limit * 60 )) ]; then
        echo "Stale lock ($current, held $(( held / 60 )) min, limit $limit min), taken over."
        rm -rf "$lock"
        continue
    fi
    if [ "$(date +%s)" -gt "$deadline" ]; then
        echo "Machine still busy after $wait_max min ($current)."
        exit 1
    fi
    if [ "$said" != "$current" ]; then echo "Machine busy (${current%%|*}): waiting."; said=$current; fi
    sleep "${LOCK_POLL:-30}"
done
