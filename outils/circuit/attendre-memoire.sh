#!/bin/sh
# Waits before a build until the machine has enough free memory (#249): the
# Linux runner runs several jobs at once, and a link of veldrad can take
# 1-2 GB. MIN_MB (default 2500) of MemAvailable; gives up waiting after
# WAIT_MIN minutes (default 60) and builds anyway.
min=${MIN_MB:-2500}
end=$(( $(date +%s) + ${WAIT_MIN:-60} * 60 ))
said=
while :; do
    avail=$(awk '/^MemAvailable:/ {print int($2 / 1024)}' /proc/meminfo)
    [ "$avail" -ge "$min" ] && { [ -n "$said" ] && echo "Memory free again ($avail MB)."; exit 0; }
    [ "$(date +%s)" -ge "$end" ] && { echo "Still only $avail MB free: building anyway."; exit 0; }
    [ -z "$said" ] && { echo "Only $avail MB free (< $min): waiting."; said=1; }
    sleep 15
done
