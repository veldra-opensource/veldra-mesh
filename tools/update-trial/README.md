# Local update trial

Checks the whole update path of a release **before** publishing it, without
the real signing key and without sending anything to users. The real
publishing scripts (`outils/github/manifeste-maj.mjs`, `signer-maj.mjs`) make
the Release; only the key and the place it is served from are fake.

| What | Where | Script |
|---|---|---|
| A finds B on "GitHub", checks signature and fingerprints, refuses a damaged file, installs B, restarts on it by itself, keeps settings and token, replaces the window too | Windows test machine | [`outils/circuit/essai-maj-locale.ps1`](../../outils/circuit/essai-maj-locale.ps1) |
| The Windows installer (NSIS) of the candidate, built like the "Paquets" workflow, installed silently over the installed Veldra Mesh, which then starts on its real data | Windows test machine | same, with `-Installateur` |
| Docker server: takes B from "GitHub", installs it, restarts (real launcher, previous version kept); a second server with no GitHub takes B from the first, peer to peer; a published build refuses the trial Release | Linux, Docker (private network of [`tools/chain/lib.sh`](../chain/lib.sh)) | [`p2p.sh`](p2p.sh) |

## How it stays harmless

- **Trial builds only.** The cargo feature `update-trial` (off everywhere
  else, no workflow turns it on) is what lets a build read
  `VELDRA_TRIAL_GITHUB` (the fake GitHub, loopback or `*.trial` addresses
  only) and `VELDRA_TRIAL_RELEASE_KEYS` (the keys it trusts), and
  `VELDRA_TRIAL_BUILD` at build time (B's higher number). A published build
  ignores all three: tested by `published_build_ignores_trial_github`.
- **A throwaway key.** [`prepare.mjs`](prepare.mjs) makes a new Ed25519 key
  for each run and keeps the private half in memory only. A trial build trusts
  that key and nothing else, so it never takes a real release, and a published
  build never takes a trial one (it only trusts `signature-maj.pub`).
- **Kept off the real network.** On Linux, every node runs in the cut-off
  Docker network of the test chain. On Windows, two firewall rules block
  everything but loopback for the trial's `veldrad.exe` and `veldra.exe`
  while the trial runs (removed at the end), so the trial builds never join
  the real Veldra network; the script needs an administrator session for
  that, and stops before starting anything without one.
- **Nothing published.** The fake GitHub ([`fake-github.mjs`](fake-github.mjs))
  listens on 127.0.0.1 (Windows) or inside the cut-off Docker network
  (Linux). Even if a trial build did meet a real Veldra, the real ones refuse
  its key (step 4 of `p2p.sh` checks that a published build is offered the
  trial Release and refuses it). The Windows script deletes the trial `.exe`
  from `target\release` at the end.

## Needs

- Windows: Rust (MSVC), Git, **Node.js 20+** (`node`; `npx` too with
  `-Installateur`), an administrator PowerShell, and the machine lock.
- Linux: Docker, `jq`, Node.js 20+, sudo for iptables (like the test chain).

## What still needs a real release

- the signature made by the "Paquets" workflow with the real key, after the
  creator's approval, and the Release as GitHub really serves it;
- installed versions finding it on their own (every 10 minutes, or the next
  night for a server). Right after each release, check one real update on the
  test machine (docs/HOW-WE-WORK.md).

## By hand

```sh
# Linux, two trial builds of the same commit:
cargo build --release -p veldrad -p veldra-e2e --features veldrad/update-trial
mkdir -p /tmp/a && cp target/release/veldrad target/release/veldra-e2e /tmp/a/
VELDRA_TRIAL_BUILD=$(( $(git log -1 --format=%ct) + 1000 )) \
  cargo build --release -p veldrad --features veldrad/update-trial
cp target/release/veldrad /tmp/b-veldrad
tools/update-trial/p2p.sh /tmp/a /tmp/b-veldrad [published veldrad]
```

The binaries must stay under 300 MB (`MAX_FILE_BYTES`): use release builds,
or `strip` a debug build.
