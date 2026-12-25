#!/bin/sh
# Checks outils/circuit/a-tester.sh on a throwaway repository, with a fake
# curl that answers the commit statuses (#263): an images-only push after a
# red one is tested, and so is dev when it is not green.
set -eu
here=$(cd "$(dirname "$0")/../.." && pwd)
script="$here/outils/circuit/a-tester.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fail() { echo "FAIL: $*"; exit 1; }

# Fake curl: success for the commits listed in $tmp/green.
mkdir "$tmp/bin"
cat > "$tmp/bin/curl" <<'FAKE'
#!/bin/sh
for a in "$@"; do url=$a; done
sha=$(printf %s "$url" | sed 's#.*/commits/\([0-9a-f]*\)/statuses.*#\1#')
if grep -qx "$sha" "$GREEN"; then
  echo '[{"context":"Tests / linux (push)","status":"success"}]'
else
  echo '[{"context":"Tests / linux (push)","status":"failure"}]'
fi
FAKE
chmod +x "$tmp/bin/curl"
export PATH="$tmp/bin:$PATH" GREEN="$tmp/green" CONTEXTE="Tests / linux" JETON=x
: > "$GREEN"

git init -q -b dev "$tmp/origin"
cd "$tmp/origin"
git config user.email t@t; git config user.name t
mkdir -p service docs
echo 1 > service/a.rs; git add -A; git commit -qm base
DEV=$(git rev-parse HEAD); echo "$DEV" >> "$GREEN"
git checkout -qb work
echo 2 > service/a.rs; git commit -qam code; RED=$(git rev-parse HEAD)
echo x > docs/image.png; git add -A; git commit -qm images; IMG=$(git rev-parse HEAD)
export DEPOT_URL="$tmp/origin"
run() { AVANT=$1 sh "$script" 2>/dev/null; }

git checkout -q "$RED"
[ "$(run "$DEV")" = oui ] || fail "code push not tested"
git checkout -q "$IMG"
[ "$(run "$RED")" = oui ] || fail "images-only push after a red one skipped the tests"
echo "$RED" >> "$GREEN"
[ "$(run "$RED")" = non ] || fail "images-only push after a green one tested again"
# dev itself, its previous commit red: never compared with itself.
git checkout -q dev; mkdir -p docs; echo y > docs/b.md; git add -A; git commit -qm docs; D2=$(git rev-parse HEAD)
git checkout -q "$D2"
[ "$(run "$RED")" = oui ] || fail "dev compared with itself"
# New branch from a red dev: tested.
: > "$GREEN"
[ "$(run "")" = oui ] || fail "new branch compared with a red dev"
echo "a-tester.sh: all checks passed"
