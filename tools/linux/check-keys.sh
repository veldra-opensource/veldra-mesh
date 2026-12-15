#!/bin/sh
# Checks that the update signing keys embedded in tools/linux/install-server.sh
# are exactly those of crates/veldra-core/signature-maj.pub.
#
# Usage: tools/linux/check-keys.sh   (from anywhere in the repository)
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
pub=$root/crates/veldra-core/signature-maj.pub
script=$root/tools/linux/install-server.sh

keys_of_pub=$(sed 's/#.*//' "$pub" | grep -oE '^[[:space:]]*[0-9a-fA-F]{64}[[:space:]]*$' \
    | tr -d ' \t' | tr 'A-F' 'a-f' | sort -u)
keys_of_script=$(sed -n '/^RELEASE_KEYS="/,/^"/p' "$script" | sed 's/#.*//' \
    | grep -oE '^[[:space:]]*[0-9a-fA-F]{64}[[:space:]]*$' | tr -d ' \t' | tr 'A-F' 'a-f' | sort -u)

if [ -z "$keys_of_pub" ]; then
    echo "check-keys: no key in $pub" >&2
    exit 1
fi
# shellcheck disable=SC2086 # one key per line
if [ "$keys_of_pub" != "$keys_of_script" ]; then
    echo "check-keys: RELEASE_KEYS in tools/linux/install-server.sh differs from crates/veldra-core/signature-maj.pub" >&2
    echo "signature-maj.pub:" >&2
    printf '  %s\n' $keys_of_pub >&2
    echo "install-server.sh:" >&2
    printf '  %s\n' $keys_of_script >&2
    exit 1
fi
echo "check-keys: OK ($(printf '%s\n' "$keys_of_pub" | wc -l | tr -d ' ') key(s))"
