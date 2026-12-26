#!/bin/sh
# Tells whether the Rust tests must run for this push: prints "oui" (yes) or
# "non" (no). Called by the Forgejo workflows, in the fetched code directory.
#
# "non" in two cases:
#   1. this commit already has a green status for the same job (the same
#      commit moves from a work branch to dev: no need to test it again);
#   2. no file that matters for the tests changed since the previous push,
#      AND that previous commit is green for the same job (UI, documentation,
#      images…). When it is not green (failed, still running, never tested),
#      the comparison is made with dev instead: an images-only push after a
#      red one used to make the branch green without testing anything, and
#      rule 1 then skipped the tests on dev too (#263).
# When in doubt (unknown previous commit, silent API…), "oui".
#
# Variables: DEPOT_URL (Forgejo repository URL), JETON (token), AVANT (commit
# before the push, may be empty or 000…), CONTEXTE (e.g. "Tests / linux"),
# CHEMINS (grep -E patterns of the files that matter, optional).
set -u
CHEMINS=${CHEMINS:-'^(crates/|service/|vendor/|Cargo\.(toml|lock)$|rust-toolchain|\.cargo/|\.forgejo/workflows/tests\.yml$|outils/circuit/a-tester\.sh$)'}
SHA=$(git rev-parse HEAD)
oui() { echo "oui"; echo "Tests lancés : $1" >&2; exit 0; }
non() { echo "non"; echo "Tests sautés : $1" >&2; exit 0; }

API=$(printf %s "$DEPOT_URL" | sed 's#^\(https*://[^/]*\)/\(.*\)$#\1/api/v1/repos/\2#; s#\.git$##')
# Green for this job: a success status whose context starts with "$CONTEXTE ".
vert() {
  [ -n "${CONTEXTE:-}" ] || return 1
  curl -sf -H "Authorization: token $JETON" "$API/commits/$1/statuses?limit=50" \
    | sed 's/},{/}\n{/g' | grep -F "\"context\":\"$CONTEXTE " | grep -q '"status":"success"'
}

if vert "$SHA"; then
  non "le commit $SHA est déjà vert pour « $CONTEXTE »"
fi

case "${AVANT:-}" in ""|0000000000000000000000000000000000000000) ;;
*)
  if ! vert "$AVANT"; then
    echo "Commit précédent $AVANT pas vert pour « ${CONTEXTE:-?} » : comparaison avec dev." >&2
    AVANT=
  fi ;;
esac

case "${AVANT:-}" in ""|0000000000000000000000000000000000000000)
  # New branch, or previous push not green: compare with dev (at worst, we
  # test a bit too much).
  git -c http.extraHeader="Authorization: token $JETON" fetch -q --depth=1 "$DEPOT_URL" refs/heads/dev 2>/dev/null \
    || oui "pas de point de comparaison"
  AVANT=$(git rev-parse FETCH_HEAD)
  [ "$AVANT" != "$SHA" ] || oui "pas de commit vert à comparer"
  vert "$AVANT" || oui "dev ($AVANT) pas vert pour « ${CONTEXTE:-?} »" ;;
*)
  git cat-file -e "$AVANT^{commit}" 2>/dev/null \
    || git -c http.extraHeader="Authorization: token $JETON" fetch -q --depth=1 "$DEPOT_URL" "$AVANT" 2>/dev/null \
    || oui "commit précédent $AVANT introuvable" ;;
esac

CHANGES=$(git diff --name-only "$AVANT" "$SHA") || oui "comparaison impossible"
[ -n "$CHANGES" ] || non "aucun fichier changé"
if printf '%s\n' "$CHANGES" | grep -qE "$CHEMINS"; then
  oui "fichiers changés : $(printf '%s\n' "$CHANGES" | grep -E "$CHEMINS" | head -5 | tr '\n' ' ')"
fi
non "rien qui touche les tests Rust ($(printf '%s\n' "$CHANGES" | wc -l) fichiers : interface, docs…)"
