#!/bin/sh
# Removes the Veldra Mesh server installed by tools/linux/install-server.sh.
#
# Stops and removes the systemd service, the launcher and /opt/veldra, and
# closes the firewall ports the installer opened. The data
# (/var/lib/veldra: identity, catalogue, settings, downloads by default)
# is kept unless --purge is given; --purge also removes the `veldra`
# system user. A downloads or shares folder outside /var/lib/veldra is
# never removed.
#
# Usage (as root): uninstall-server.sh [--purge [--yes]]
set -eu

OPT=/opt/veldra
DATA=/var/lib/veldra
SVC_USER=veldra
UNIT=veldra
UNIT_FILE=/etc/systemd/system/$UNIT.service
WEB_PORT=47821
DIRECT_PORT=47820
OPEN_PORTS="47812/tcp 47812/udp 47813/tcp 47814/udp 47817/udp"
LAN_RANGES="10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 100.64.0.0/10"

PURGE=0
YES=0

say() { printf '%s\n' "$*"; }
die() { printf 'ERROR: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
    case "$1" in
        --purge) PURGE=1 ;;
        --yes | -y) YES=1 ;;
        -h | --help)
            say "Usage: uninstall-server.sh [--purge [--yes]]   (as root)"
            say "  --purge   also delete $DATA (identity, catalogue, settings) and the $SVC_USER user"
            say "  --yes     do not ask for confirmation"
            exit 0
            ;;
        *) die "unknown option: $1" ;;
    esac
    shift
done

[ "$(id -u)" = 0 ] || die "run as root (sudo sh uninstall-server.sh)"

downloads=
if [ -f "$UNIT_FILE" ]; then
    downloads=$(sed -n 's/^Environment="VELDRA_TELECHARGEMENTS=\(.*\)"$/\1/p' "$UNIT_FILE" | head -n 1)
fi

if [ "$PURGE" = 1 ] && [ "$YES" = 0 ]; then
    say "This deletes $DATA: the server's identity, catalogue, settings and"
    say "anything downloaded there. It cannot be undone (keep a copy, or a"
    say ".veldra-serveur key file from the app, to restore the server later)."
    printf 'Type "yes" to continue: '
    answer=
    if [ -r /dev/tty ]; then
        read -r answer </dev/tty || answer=
    else
        read -r answer || answer=
    fi
    [ "$answer" = yes ] || die "cancelled, nothing removed"
fi

if command -v systemctl >/dev/null 2>&1; then
    systemctl disable --now "$UNIT" >/dev/null 2>&1 || true
fi
rm -f "$UNIT_FILE"
rm -rf "/etc/systemd/system/$UNIT.service.d"
if command -v systemctl >/dev/null 2>&1; then
    systemctl daemon-reload || true
    systemctl reset-failed "$UNIT" >/dev/null 2>&1 || true
fi
rm -rf "$OPT"
say "Service $UNIT and $OPT removed."

# Firewall rules added by the installer (best effort).
if command -v ufw >/dev/null 2>&1 && ufw status 2>/dev/null | grep -q "Status: active"; then
    for p in $OPEN_PORTS; do
        ufw delete allow "$p" >/dev/null 2>&1 || true
    done
    for r in $LAN_RANGES; do
        for p in $DIRECT_PORT $WEB_PORT; do
            ufw delete allow from "$r" to any port "$p" proto tcp >/dev/null 2>&1 || true
        done
    done
    say "ufw: Veldra Mesh ports closed."
elif command -v firewall-cmd >/dev/null 2>&1 && firewall-cmd --state >/dev/null 2>&1; then
    for p in $OPEN_PORTS; do
        firewall-cmd --quiet --permanent --remove-port="$p" >/dev/null 2>&1 || true
    done
    for r in $LAN_RANGES; do
        for p in $DIRECT_PORT $WEB_PORT; do
            firewall-cmd --quiet --permanent \
                --remove-rich-rule="rule family=\"ipv4\" source address=\"$r\" port port=\"$p\" protocol=\"tcp\" accept" \
                >/dev/null 2>&1 || true
        done
    done
    firewall-cmd --quiet --reload || true
    say "firewalld: Veldra Mesh ports closed."
fi

if [ "$PURGE" = 1 ]; then
    rm -rf "$DATA"
    if id "$SVC_USER" >/dev/null 2>&1; then
        userdel "$SVC_USER" 2>/dev/null || say "Could not remove the $SVC_USER user (userdel $SVC_USER)."
    fi
    if getent group "$SVC_USER" >/dev/null 2>&1; then
        groupdel "$SVC_USER" 2>/dev/null || true
    fi
    say "Data ($DATA) and the $SVC_USER user removed."
    case "$downloads" in
        "" | "$DATA" | "$DATA"/*) ;;
        *) say "Downloads folder kept: $downloads" ;;
    esac
else
    say "Data kept in $DATA (run again with --purge to delete it)."
fi
