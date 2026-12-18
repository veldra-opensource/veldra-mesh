#!/bin/sh
# Contrôles de sécurité de Veldra Mesh sous Linux (runner linux302, #249),
# pendant de controles.ps1 : mêmes contrôles, mêmes réglages.
#   sh outils/securite/controles.sh dependances|clippy|docker|tout
#   dependances  cargo deny + cargo audit (Cargo.lock et fuzz/Cargo.lock) ;
#   clippy       clippy strict (-D warnings + lints choisis) ;
#   docker       hadolint (Dockerfile), trivy (configuration, failles, secrets).
# Outils hors du dépôt : cargo-deny et cargo-audit dans le PATH, trivy et
# hadolint dans $VELDRA_OUTILS_SECURITE/bin (~/outils-securite par défaut).
set -u
cd "$(dirname "$0")/../.."
controle=${1:-tout}
outils=${VELDRA_OUTILS_SECURITE:-$HOME/outils-securite}
export CARGO_TERM_COLOR=never
echecs=""

etape() { printf '\n=== %s\n' "$1"; }
lancer() {
    nom=$1; shift
    if "$@"; then echo "  OK  $nom"; else echo "  ÉCHEC  $nom (code $?)"; echecs="$echecs ; $nom"; fi
}

dependances() {
    etape 'cargo deny (avis RustSec, licences, sources, doublons)'
    lancer 'cargo deny' cargo deny --locked check --show-stats
    lancer 'cargo deny (fuzz)' cargo deny --manifest-path fuzz/Cargo.toml check advisories sources
    etape 'cargo audit (avis RustSec)'
    lancer 'cargo audit' cargo audit --file Cargo.lock
    lancer 'cargo audit (fuzz)' cargo audit --file fuzz/Cargo.lock
}

clippy() {
    # Mêmes lints que controles.ps1 ($LintsClippy).
    etape 'clippy strict : veldra-core, veldrad, fuzz'
    lancer 'clippy' cargo clippy --locked -p veldra-core -p veldrad --all-targets -- \
        -D warnings -D clippy::dbg_macro -D clippy::todo -D clippy::unimplemented \
        -D clippy::mem_forget -D clippy::undocumented_unsafe_blocks \
        -D clippy::unnecessary_safety_comment -D clippy::lossy_float_literal \
        -D clippy::rc_mutex -D clippy::manual_ok_or -D clippy::inefficient_to_string
    lancer 'clippy (fuzz)' cargo clippy --manifest-path fuzz/Cargo.toml --all-targets -- -D warnings
}

docker_() {
    etape 'hadolint (Dockerfile)'
    lancer 'hadolint' "$outils/bin/hadolint" Dockerfile
    etape 'trivy : configuration (Dockerfile, compose)'
    lancer 'trivy config' "$outils/bin/trivy" config --quiet --exit-code 1 --severity HIGH,CRITICAL .
    etape 'trivy : failles des dépendances et secrets dans le dépôt'
    lancer 'trivy fs' "$outils/bin/trivy" fs --quiet --exit-code 1 --severity HIGH,CRITICAL \
        --scanners vuln,secret --skip-dirs target --skip-dirs fuzz/target \
        --skip-dirs app/ui/node_modules .
}

case "$controle" in
    dependances) dependances ;;
    clippy) clippy ;;
    docker) docker_ ;;
    tout) dependances; clippy; docker_ ;;
    *) echo "contrôle inconnu : $controle" >&2; exit 2 ;;
esac

if [ -n "$echecs" ]; then printf '\nÉchecs :%s\n' "$echecs"; exit 1; fi
printf '\nTous les contrôles demandés sont verts.\n'
