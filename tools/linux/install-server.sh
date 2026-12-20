#!/bin/sh
# Veldra Mesh server on a plain Linux machine, without Docker.
#
# Installs the `veldrad` service (relay + built-in web page on port 47821)
# as a systemd system service, the same way the Docker image runs it (see
# Dockerfile, outils/docker/veldra-docker.sh and docs/DOCKER.md):
#
#   /opt/veldra/veldrad              binary installed by this script
#   /opt/veldra/veldra-server-run    launcher (restarts, rollback, log)
#   /var/lib/veldra                  data (identity, catalogue, settings): back it up
#   /var/lib/veldra/bin              signed updates installed by the service itself
#   /var/lib/veldra/downloads        downloads (default, see --downloads)
#   /etc/systemd/system/veldra.service
#
# The binary comes from the newest signed GitHub Release for this machine
# (application release `vX.Y.Z` or server release `serveur-vX.Y.Z`). The
# signed manifest is checked exactly like the service does
# (crates/veldra-core/src/release.rs): Ed25519 signature by a key of
# crates/veldra-core/signature-maj.pub, then size and SHA-256 of the binary.
# Anything that does not match is refused.
#
# Run it again to upgrade: the data is kept.
#
# Usage (as root):
#   install-server.sh [--downloads DIR] [--shares DIR | --no-shares]
#                     [--no-firewall] [--binary PATH] [--dry-run]
#
# Needs: systemd, curl, python3, openssl 3 or newer, sha256sum.
set -eu

REPO=veldra-opensource/veldra-mesh
# Public keys that can sign an update. Keep in sync with
# crates/veldra-core/signature-maj.pub (checked by tools/linux/check-keys.sh).
RELEASE_KEYS="
202e10cf582258939d935adb91544c7b924dbeefb2dfd3b1b5f120bb4d02eef4
"

OPT=/opt/veldra
DATA=/var/lib/veldra
SVC_USER=veldra
UNIT=veldra
UNIT_FILE=/etc/systemd/system/$UNIT.service
LAUNCHER=$OPT/veldra-server-run
WEB_PORT=47821
DIRECT_PORT=47820
# Peer-to-peer ports (Settings › Server › Ports can change the first four).
OPEN_PORTS="47812/tcp 47812/udp 47813/tcp 47814/udp 47817/udp"
LAN_RANGES="10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 100.64.0.0/10"
MAX_MANIFEST=262144
MAX_BINARY=314572800

DOWNLOADS=
SHARES=
SHARES_SET=0
BINARY=
DRY_RUN=0
FIREWALL=1

say() { printf '%s\n' "$*"; }
warn() { printf 'WARNING: %s\n' "$*" >&2; }
die() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }

usage() {
    cat <<'EOF'
Veldra Mesh server installer (Linux, without Docker).

Usage: install-server.sh [options]   (as root)

  --downloads DIR   folder for downloads (default /var/lib/veldra/downloads)
  --shares DIR      folder whose subfolders can be shared (VELDRA_PARTAGES)
  --no-shares       forget the shares folder given before
  --no-firewall     do not touch ufw / firewalld
  --binary PATH     install this veldrad instead of the signed GitHub
                    release (tests only: NOT verified)
  --dry-run         find, verify and download the release, install nothing
                    (does not need root)
  -h, --help        this help

Run it again to upgrade; data in /var/lib/veldra is kept.
EOF
}

while [ $# -gt 0 ]; do
    case "$1" in
        --downloads) [ $# -ge 2 ] || die "--downloads needs a folder"; DOWNLOADS=$2; shift ;;
        --downloads=*) DOWNLOADS=${1#*=} ;;
        --shares) [ $# -ge 2 ] || die "--shares needs a folder"; SHARES=$2; SHARES_SET=1; shift ;;
        --shares=*) SHARES=${1#*=}; SHARES_SET=1 ;;
        --no-shares) SHARES=; SHARES_SET=1 ;;
        --no-firewall) FIREWALL=0 ;;
        --binary) [ $# -ge 2 ] || die "--binary needs a file"; BINARY=$2; shift ;;
        --binary=*) BINARY=${1#*=} ;;
        --dry-run) DRY_RUN=1 ;;
        -h | --help) usage; exit 0 ;;
        *) usage >&2; die "unknown option: $1" ;;
    esac
    shift
done

# --- Checks ------------------------------------------------------------------

need() {
    command -v "$1" >/dev/null 2>&1 || die "$1 is required ($2)"
}

# Folder given on the command line: absolute, and nothing systemd or the
# unit file would read in a special way.
check_dir() {
    case "$1" in
        /*) ;;
        *) die "$2 must be an absolute path: $1" ;;
    esac
    case "$1" in
        *[!A-Za-z0-9._/+@,=\ -]*) die "$2: only letters, digits, spaces and ._/+@,=- are allowed: $1" ;;
        / | /etc* | /usr* | /bin* | /sbin* | /lib* | /boot* | /proc* | /sys* | /dev* | /run*)
            die "$2 cannot be a system folder: $1" ;;
    esac
}

platform() {
    case "$(uname -m)" in
        x86_64 | amd64) echo linux-x86_64 ;;
        aarch64 | arm64) echo linux-aarch64 ;;
        *) die "processor $(uname -m) not supported (64-bit Intel/AMD or ARM only)" ;;
    esac
}

[ "$(uname -s)" = Linux ] || die "Linux only"
PLATFORM=$(platform)
if [ "$DRY_RUN" = 0 ]; then
    [ "$(id -u)" = 0 ] || die "run as root (sudo sh install-server.sh)"
    need systemctl "systemd"
    [ -d /run/systemd/system ] || die "systemd is not running on this machine"
    need useradd "passwd / shadow-utils"
    need runuser "util-linux"
fi
if [ -z "$BINARY" ]; then
    need curl "curl"
    need python3 "python3"
    need openssl "openssl 3"
    need sha256sum "coreutils"
    case "$(openssl version 2>/dev/null)" in
        "OpenSSL "[3-9].*) ;;
        *) die "OpenSSL 3 or newer is required to check the Ed25519 signature (found: $(openssl version 2>/dev/null || echo none))" ;;
    esac
fi

# Settings of the previous install are kept unless changed on the command line.
previous_env() {
    [ -f "$UNIT_FILE" ] || return 0
    sed -n "s/^Environment=\"$1=\(.*\)\"\$/\1/p" "$UNIT_FILE" | head -n 1
}
[ -n "$DOWNLOADS" ] || DOWNLOADS=$(previous_env VELDRA_TELECHARGEMENTS)
[ -n "$DOWNLOADS" ] || DOWNLOADS=$DATA/downloads
[ "$SHARES_SET" = 1 ] || SHARES=$(previous_env VELDRA_PARTAGES)
check_dir "$DOWNLOADS" "--downloads"
[ -z "$SHARES" ] || check_dir "$SHARES" "--shares"
if [ -n "$SHARES" ] && [ ! -d "$SHARES" ]; then
    die "--shares: folder not found: $SHARES"
fi

TMP=$(mktemp -d "${TMPDIR:-/tmp}/veldra-install.XXXXXX")
trap 'rm -rf "$TMP"' EXIT INT TERM

# --- Signed release ------------------------------------------------------------

# JSON handling and the exact bytes that were signed. Same rules as
# Release::verify / ReleaseBody::validate (crates/veldra-core/src/release.rs).
PY=$(cat <<'PYEOF'
import base64, json, re, sys

ALLOWED = ("veldra", "veldrad", "veldra.exe", "veldrad.exe")
HEX64 = re.compile(r"^[0-9a-fA-F]{64}$")
DER_PREFIX = bytes.fromhex("302a300506032b6570032100")


def fail(msg):
    print(msg, file=sys.stderr)
    sys.exit(1)


def no_duplicates(pairs):
    seen = {}
    for k, v in pairs:
        if k in seen:
            fail("duplicate field: " + k)
        seen[k] = v
    return seen


def load(path):
    with open(path, "rb") as f:
        return json.loads(f.read().decode("utf-8"), object_pairs_hook=no_duplicates)


def candidates(path, platform, repo):
    # Newest first (GitHub order): the first releases of each kind that
    # carry a signed manifest and this platform's veldrad.
    prefix = ("https://github.com/" + repo + "/releases/download/").lower()
    per_kind = {"app": 0, "server": 0}
    for r in load(path):
        if not isinstance(r, dict) or r.get("draft") or r.get("prerelease"):
            continue
        tag = str(r.get("tag_name", ""))
        if re.match(r"^serveur-v[0-9]+\.[0-9]+\.[0-9]+$", tag):
            kind, manifest = "server", "maj-serveur-signee.json"
        elif re.match(r"^v[0-9]+\.[0-9]+\.[0-9]+$", tag):
            kind, manifest = "app", "maj-signee.json"
        else:
            continue
        assets = {}
        for a in r.get("assets") or []:
            url = str(a.get("browser_download_url", ""))
            if url.lower().startswith(prefix):
                assets[str(a.get("name", ""))] = url
        binary = "maj-%s-veldrad" % platform
        if manifest not in assets or binary not in assets or per_kind[kind] >= 3:
            continue
        per_kind[kind] += 1
        print("\t".join((kind, tag, assets[manifest], assets[binary])))


def u64(v, what):
    if type(v) is not int or v < 0 or v >= 2**64:
        fail(what + ": not a number")
    return v


def text(v, what):
    if type(v) is not str:
        fail(what + ": not a string")
    return v


def extract(path, platform, out, keys):
    release = load(path)
    if type(release) is not dict or type(release.get("body")) is not dict:
        fail("manifest: no body")
    b = release["body"]
    for field in ("build", "commit", "published_at", "notes", "packages"):
        if field not in b:
            fail("manifest: missing " + field)
    if type(b["packages"]) is not list:
        fail("manifest: packages")
    # Same fields, same order as the Rust structures: these are the signed bytes.
    body = {
        "build": u64(b["build"], "build"),
        "commit": text(b["commit"], "commit"),
        "published_at": u64(b["published_at"], "published_at"),
        "notes": text(b["notes"], "notes"),
        "packages": [],
    }
    for p in b["packages"]:
        if type(p) is not dict or type(p.get("files")) is not list:
            fail("manifest: package")
        files = []
        for f in p["files"]:
            if type(f) is not dict:
                fail("manifest: file")
            files.append({
                "name": text(f.get("name"), "name"),
                "sha256": text(f.get("sha256"), "sha256"),
                "size": u64(f.get("size"), "size"),
            })
        body["packages"].append({"platform": text(p.get("platform"), "platform"), "files": files})
    # ReleaseBody::validate
    if len(body["notes"].encode("utf-8")) > 2000 or len(body["commit"].encode("utf-8")) > 40 \
            or len(body["packages"]) > 8:
        fail("manifest: too long")
    for p in body["packages"]:
        if not p["platform"] or len(p["platform"].encode("utf-8")) > 40 \
                or not p["files"] or len(p["files"]) > 8:
            fail("manifest: bad package")
        for f in p["files"]:
            n = f["name"]
            if not n or len(n) > 64 or n.startswith(".") or not re.match(r"^[A-Za-z0-9._-]+$", n) \
                    or not HEX64.match(f["sha256"]) or f["size"] == 0 or f["size"] > 300 * 1024 * 1024:
                fail("manifest: bad file entry")
    signed = json.dumps(body, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    with open(out + "/body.bin", "wb") as f:
        f.write(signed)
    trusted = [k.lower() for k in keys]
    n = 0
    for s in release.get("signatures") or []:
        if type(s) is not dict:
            continue
        key, sig = s.get("cle"), s.get("sig")
        if type(key) is not str or type(sig) is not str or not HEX64.match(key) \
                or key.lower() not in trusted or not re.match(r"^[0-9a-fA-F]{128}$", sig):
            continue
        n += 1
        der = DER_PREFIX + bytes.fromhex(key)
        with open("%s/key%d.pem" % (out, n), "w") as f:
            f.write("-----BEGIN PUBLIC KEY-----\n%s\n-----END PUBLIC KEY-----\n"
                    % base64.b64encode(der).decode())
        with open("%s/sig%d.bin" % (out, n), "wb") as f:
            f.write(bytes.fromhex(sig))
        print("sig %d %s" % (n, key.lower()))
    pkg = [p for p in body["packages"] if p["platform"] == platform]
    if not pkg:
        print("nopkg %d" % body["build"])
        return
    files = pkg[0]["files"]
    for f in files:
        if f["name"] not in ALLOWED:
            fail("manifest: file refused (" + f["name"] + ")")
    d = [f for f in files if f["name"] == "veldrad"]
    if not d:
        print("nopkg %d" % body["build"])
        return
    print("pkg %d %s %d" % (body["build"], d[0]["sha256"].lower(), d[0]["size"]))


cmd = sys.argv[1]
if cmd == "candidates":
    candidates(sys.argv[2], sys.argv[3], sys.argv[4])
elif cmd == "extract":
    extract(sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5:])
else:
    fail("unknown command")
PYEOF
)

py() { python3 -I -c "$PY" "$@"; }

fetch() {
    # $1 url, $2 output, $3 maximum size
    curl -fsSL --proto '=https' --proto-redir '=https' --tlsv1.2 --retry 2 \
        --connect-timeout 20 --max-filesize "$3" \
        -H 'Accept: application/vnd.github+json' -A veldra-mesh-installer \
        -o "$2" "$1"
}

# Verifies a manifest. Prints "<build> <sha256> <size>" when it is signed by
# a trusted key and has this platform's veldrad, nothing when it has no
# package for this platform. Stops the install on a bad signature.
verify_manifest() {
    dir=$1
    keys=$(printf '%s\n' "$RELEASE_KEYS" | sed 's/#.*//' | tr -s ' \t\n' ' ')
    # shellcheck disable=SC2086 # one argument per key
    info=$(py extract "$dir/manifest.json" "$PLATFORM" "$dir" $keys) \
        || die "$2: manifest refused"
    ok=0
    for n in $(printf '%s\n' "$info" | sed -n 's/^sig \([0-9]*\) .*/\1/p'); do
        if openssl pkeyutl -verify -pubin -inkey "$dir/key$n.pem" -rawin \
            -in "$dir/body.bin" -sigfile "$dir/sig$n.bin" >/dev/null 2>&1; then
            ok=1
            break
        fi
    done
    [ "$ok" = 1 ] || die "$2: signature missing or invalid (not signed by a key of signature-maj.pub). Nothing installed."
    printf '%s\n' "$info" | sed -n 's/^pkg //p'
}

find_release() {
    say "Looking for the newest signed release for $PLATFORM..."
    fetch "https://api.github.com/repos/$REPO/releases?per_page=40" "$TMP/releases.json" 8388608 \
        || die "cannot read the releases from GitHub (network, or rate limit: try again later)"
    py candidates "$TMP/releases.json" "$PLATFORM" "$REPO" >"$TMP/candidates" \
        || die "cannot read the GitHub answer"
    best_build=0
    seen_kinds=
    i=0
    while IFS="$(printf '\t')" read -r kind tag manifest_url binary_url; do
        # The newest release of each kind that has a package for us.
        case " $seen_kinds " in *" $kind "*) continue ;; esac
        i=$((i + 1))
        dir=$TMP/m$i
        mkdir "$dir"
        fetch "$manifest_url" "$dir/manifest.json" "$MAX_MANIFEST" \
            || die "$tag: cannot download the signed manifest"
        found=$(verify_manifest "$dir" "$tag")
        [ -n "$found" ] || continue
        seen_kinds="$seen_kinds $kind"
        # shellcheck disable=SC2086 # three fields
        set -- $found
        say "  $tag: build $1, signature OK"
        if [ "$1" -gt "$best_build" ]; then
            best_build=$1
            best_sha=$2
            best_size=$3
            best_tag=$tag
            best_url=$binary_url
        fi
    done <"$TMP/candidates"
    [ "$best_build" -gt 0 ] || die "no signed release with a server for $PLATFORM on GitHub"
    say "Newest: $best_tag (build $best_build)."
}

get_binary() {
    if [ -n "$BINARY" ]; then
        [ -f "$BINARY" ] || die "--binary: file not found: $BINARY"
        warn "installing $BINARY as given: it is NOT verified (no signature, no SHA-256). For tests only."
        cp "$BINARY" "$TMP/veldrad"
    else
        find_release
        say "Downloading veldrad ($best_size bytes)..."
        fetch "$best_url" "$TMP/veldrad" "$MAX_BINARY" || die "cannot download $best_url"
        size=$(wc -c <"$TMP/veldrad" | tr -d ' ')
        [ "$size" = "$best_size" ] || die "size mismatch ($size bytes, manifest says $best_size). Nothing installed."
        sha=$(sha256sum "$TMP/veldrad" | cut -d' ' -f1)
        [ "$sha" = "$best_sha" ] || die "SHA-256 mismatch ($sha, manifest says $best_sha). Nothing installed."
        say "Size and SHA-256 match the signed manifest."
    fi
    chmod 755 "$TMP/veldrad"
    build=$("$TMP/veldrad" build-id 2>&1) \
        || die "this machine cannot run veldrad: $build"
    say "veldrad build $build runs on this machine."
}

get_binary

if [ "$DRY_RUN" = 1 ]; then
    say "Dry run: nothing installed. Would install to $OPT, data in $DATA, downloads in $DOWNLOADS${SHARES:+, shares from $SHARES}."
    exit 0
fi

# --- Install -------------------------------------------------------------------

# The relay installed by the app over SSH uses the same ports.
if systemctl is-active --quiet veldra-relais 2>/dev/null; then
    die "the Veldra relay installed by the app over SSH (veldra-relais) runs on this machine and uses the same ports. Uninstall it first (Settings › Server in the app)."
fi

if ! id "$SVC_USER" >/dev/null 2>&1; then
    nologin=$(command -v nologin 2>/dev/null || echo /usr/sbin/nologin)
    useradd --system --user-group --home-dir "$DATA" --no-create-home \
        --shell "$nologin" --comment "Veldra Mesh server" "$SVC_USER"
    say "System user $SVC_USER created."
fi
GROUP=$(id -gn "$SVC_USER")

mkdir -p "$OPT" "$DATA" "$DATA/bin"
chown root:root "$OPT"
chmod 755 "$OPT"
chown "$SVC_USER:$GROUP" "$DATA" "$DATA/bin"
# Identity and keys of the service: readable by its account only.
chmod 700 "$DATA"
if [ ! -d "$DOWNLOADS" ]; then
    mkdir -p "$DOWNLOADS"
    chown "$SVC_USER:$GROUP" "$DOWNLOADS"
elif [ -z "$(ls -A "$DOWNLOADS")" ]; then
    chown "$SVC_USER:$GROUP" "$DOWNLOADS"
fi
# A folder that is already full is never changed: check its rights.
runuser -u "$SVC_USER" -- test -w "$DOWNLOADS" \
    || warn "$DOWNLOADS is not writable by the $SVC_USER account: give it write access (chown/chmod or an ACL)."
if [ -n "$SHARES" ]; then
    runuser -u "$SVC_USER" -- test -r "$SHARES" -a -x "$SHARES" \
        || warn "$SHARES is not readable by the $SVC_USER account: nothing can be shared from it."
fi

# Binary: replaced atomically, the running service keeps its file.
cp "$TMP/veldrad" "$OPT/veldrad.new"
chown root:root "$OPT/veldrad.new"
chmod 755 "$OPT/veldrad.new"
mv -f "$OPT/veldrad.new" "$OPT/veldrad"

cat >"$LAUNCHER.new" <<'LAUNCHEOF'
#!/bin/sh
# Veldra Mesh server launcher (installed by tools/linux/install-server.sh,
# same behaviour as outils/docker/veldra-docker.sh).
#
# Runs the newest of the installed binary (/opt/veldra/veldrad) and the
# version the service installed by itself ($VELDRA_INSTALL_DIR/veldrad),
# restarts it when it asks (exit code 75: settings applied, restart from
# the app), and sets aside (.refusee) a self-installed version that fails
# three times within a minute, going back to the previous one (.precedent).
# The log goes to $VELDRA_JOURNAL (read by the app and the web page) and to
# the systemd journal.
set -eu

DATA="${XDG_DATA_HOME:-/var/lib/veldra}"
JOURNAL="${VELDRA_JOURNAL:-$DATA/journal.log}"
BASE_BIN=/opt/veldra/veldrad
MAJ_BIN="${VELDRA_INSTALL_DIR:-$DATA/bin}/veldrad"
echecs=0

log() { echo "veldra-server: $*" >>"$JOURNAL"; }

# Log kept small: the old one is set aside beyond 5 MB.
rotate() {
    if [ -f "$JOURNAL" ] && [ "$(stat -c %s "$JOURNAL")" -gt 5242880 ]; then
        mv -f "$JOURNAL" "$JOURNAL.1"
        : >"$JOURNAL"
    fi
}

choose() {
    if [ -x "$MAJ_BIN" ]; then
        maj=$("$MAJ_BIN" build-id 2>/dev/null || echo 0)
        base=$("$BASE_BIN" build-id 2>/dev/null || echo 0)
        case "$maj" in '' | *[!0-9]*) maj=0 ;; esac
        case "$base" in '' | *[!0-9]*) base=0 ;; esac
        if [ "$maj" -ge "$base" ] && [ "$maj" -gt 0 ]; then
            echo "$MAJ_BIN"
            return
        fi
    fi
    echo "$BASE_BIN"
}

rotate
touch "$JOURNAL"
# The systemd journal shows the same log.
tail -n 0 -F "$JOURNAL" 2>/dev/null &

while :; do
    rotate
    bin=$(choose)
    debut=$(date +%s)
    code=0
    "$bin" run >>"$JOURNAL" 2>&1 || code=$?
    if [ "$code" -eq 75 ]; then
        echecs=0
        log "restarting the service..."
        sleep 1
        continue
    fi
    if [ "$bin" = "$MAJ_BIN" ] && [ $(( $(date +%s) - debut )) -lt 60 ] && [ "$code" -ne 0 ]; then
        echecs=$((echecs + 1))
        if [ "$echecs" -ge 3 ]; then
            log "the version installed by an update does not start (code $code): back to the previous version."
            mv -f "$MAJ_BIN" "$MAJ_BIN.refusee"
            if [ -x "$MAJ_BIN.precedent" ]; then
                mv -f "$MAJ_BIN.precedent" "$MAJ_BIN"
            fi
            echecs=0
        fi
        sleep 2
        continue
    fi
    log "the service stopped (code $code)."
    sleep 1
    exit "$code"
done
LAUNCHEOF
chown root:root "$LAUNCHER.new"
chmod 755 "$LAUNCHER.new"
mv -f "$LAUNCHER.new" "$LAUNCHER"

# ProtectHome=read-only would block downloads under /home or /root.
case "$DOWNLOADS" in
    /home/* | /root/*) protect_home=no ;;
    *) protect_home=read-only ;;
esac
shares_env=
[ -z "$SHARES" ] || shares_env="Environment=\"VELDRA_PARTAGES=$SHARES\""

cat >"$UNIT_FILE.new" <<EOF
# Veldra Mesh server (installed by tools/linux/install-server.sh).
# Local changes: systemctl edit $UNIT (an install again rewrites this file).
[Unit]
Description=Veldra Mesh server (veldrad)
Documentation=https://github.com/$REPO/blob/main/docs/DOCKER.md
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=$SVC_USER
Group=$GROUP
WorkingDirectory=$DATA
Environment="VELDRA_RELAIS=1"
Environment="VELDRA_INSTALL_KIND=linux"
Environment="VELDRA_INSTALL_DIR=$DATA/bin"
Environment="MALLOC_ARENA_MAX=2"
Environment="VELDRA_CONNEXION_DIRECTE=$DIRECT_PORT"
Environment="VELDRA_PAGE_WEB=$WEB_PORT"
Environment="XDG_DATA_HOME=$DATA"
Environment="HOME=$DATA"
Environment="VELDRA_TELECHARGEMENTS=$DOWNLOADS"
$shares_env
Environment="VELDRA_JOURNAL=$DATA/journal.log"
ExecStart=$LAUNCHER
Restart=always
RestartSec=5
TimeoutStopSec=30
LimitNOFILE=65536
UMask=0022
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=$protect_home
ReadWritePaths="$DATA" "$DOWNLOADS"
PrivateTmp=yes
PrivateDevices=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectControlGroups=yes
RestrictSUIDSGID=yes
RestrictRealtime=yes
RestrictNamespaces=yes
LockPersonality=yes
SystemCallArchitectures=native

[Install]
WantedBy=multi-user.target
EOF
mv -f "$UNIT_FILE.new" "$UNIT_FILE"

systemctl daemon-reload
systemctl enable "$UNIT" >/dev/null 2>&1 || systemctl enable "$UNIT"
systemctl restart "$UNIT"
say "Service $UNIT started (systemctl status $UNIT, journalctl -u $UNIT)."

# --- Firewall --------------------------------------------------------------------

if [ "$FIREWALL" = 1 ]; then
    if command -v ufw >/dev/null 2>&1 && ufw status 2>/dev/null | grep -q "Status: active"; then
        for p in $OPEN_PORTS; do
            ufw allow "$p" comment "Veldra Mesh" >/dev/null || warn "ufw: cannot open $p"
        done
        for r in $LAN_RANGES; do
            for p in $DIRECT_PORT $WEB_PORT; do
                ufw allow from "$r" to any port "$p" proto tcp comment "Veldra Mesh (local network)" >/dev/null \
                    || warn "ufw: cannot open $p/tcp to $r"
            done
        done
        say "ufw: peer-to-peer ports opened; $DIRECT_PORT/tcp and $WEB_PORT/tcp opened to local networks only."
    elif command -v firewall-cmd >/dev/null 2>&1 && firewall-cmd --state >/dev/null 2>&1; then
        for p in $OPEN_PORTS; do
            firewall-cmd --quiet --permanent --add-port="$p" || warn "firewalld: cannot open $p"
        done
        for r in $LAN_RANGES; do
            for p in $DIRECT_PORT $WEB_PORT; do
                firewall-cmd --quiet --permanent \
                    --add-rich-rule="rule family=\"ipv4\" source address=\"$r\" port port=\"$p\" protocol=\"tcp\" accept" \
                    || warn "firewalld: cannot open $p/tcp to $r"
            done
        done
        firewall-cmd --quiet --reload || true
        say "firewalld: peer-to-peer ports opened; $DIRECT_PORT/tcp and $WEB_PORT/tcp opened to local networks only."
    fi
fi

# --- Done ----------------------------------------------------------------------

i=0
while [ $i -lt 30 ]; do
    if curl -fsS -o /dev/null --max-time 2 "http://127.0.0.1:$WEB_PORT/" 2>/dev/null; then
        break
    fi
    i=$((i + 1))
    sleep 1
done
[ $i -lt 30 ] || warn "the web page does not answer yet: see journalctl -u $UNIT"

ip=$(ip -4 -o addr show scope global 2>/dev/null | awk '{print $4}' | cut -d/ -f1 | head -n 1)
[ -n "$ip" ] || ip=$(hostname -I 2>/dev/null | awk '{print $1}')
[ -n "$ip" ] || ip="<this machine's address>"

cat <<EOF

Veldra Mesh server installed.

  Web page:   http://$ip:$WEB_PORT
  Data:       $DATA (back it up)
  Downloads:  $DOWNLOADS${SHARES:+
  Shares:     $SHARES (each subfolder can be shared)}

Open the web page in a browser on your local network to create the account
(first start): no app needed. The app can also connect to it in
Settings › Server (address $ip, port $DIRECT_PORT, token: sudo runuser -u $SVC_USER -- env HOME=$DATA XDG_DATA_HOME=$DATA $OPT/veldrad jeton).

On your router, forward 47812/tcp+udp, 47813/tcp, 47814/udp and 47817/udp
to this machine. Never forward $DIRECT_PORT or $WEB_PORT: local network only.

The server updates itself (signed versions, into $DATA/bin).
Run this script again to upgrade by hand; tools/linux/uninstall-server.sh removes it.
EOF
