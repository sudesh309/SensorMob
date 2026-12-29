#!/usr/bin/env bash
# Install or remove a SensBridge daemon on this machine. Run as root.
#
#   scripts/install-edge.sh install pi|unoq [BINARY]
#   scripts/install-edge.sh uninstall pi|unoq
#
# Keeps an existing /etc/sensbridge/sensbridge.toml. Uninstalling keeps the
# configuration, identity, paired devices and recordings and says where.
set -euo pipefail
cd "$(dirname "$0")/.."
usage() { sed -n '2,8s/^# \{0,1\}//p' "$0"; exit 2; }
[ $# -ge 2 ] || usage
case $2 in pi | unoq) name=sensbridge-$2 ;; *) usage ;; esac
[ "$(id -u)" = 0 ] || { echo "run this script as root (sudo)" >&2; exit 1; }
unit=/etc/systemd/system/sensbridge.service

case $1 in
install)
    bin=${3:-target/aarch64-unknown-linux-musl/release/$name}
    [ -x "$bin" ] || { echo "$bin not found; build it with scripts/build-edge.sh" >&2; exit 1; }
    "$bin" --help >/dev/null || { echo "$bin does not run on this machine" >&2; exit 1; }
    getent passwd sensbridge >/dev/null ||
        useradd --system --user-group --home-dir /var/lib/sensbridge --no-create-home --shell /usr/sbin/nologin sensbridge
    groups=()
    # arduino-router: may open the socket to the UNO Q's microcontroller.
    for g in gpio i2c spi dialout arduino-router; do
        if getent group "$g" >/dev/null; then groups+=("$g"); fi
    done
    systemctl stop sensbridge.service 2>/dev/null || true
    install -m 0755 "$bin" "/usr/local/bin/$name"
    install -d -m 0755 /etc/sensbridge
    if [ ! -e /etc/sensbridge/sensbridge.toml ]; then
        sed "s/BINARY/$name/" edge-node/deploy/sensbridge.toml >/etc/sensbridge/sensbridge.toml
    fi
    "/usr/local/bin/$name" check
    sed -e "s/@BINARY@/$name/" -e "s/@GROUPS@/${groups[*]}/" edge-node/deploy/sensbridge.service >"$unit"
    if [ -d /etc/dbus-1/system.d ]; then
        install -m 0644 edge-node/deploy/sensbridge-bluetooth.conf /etc/dbus-1/system.d/
    fi
    systemctl daemon-reload
    systemctl enable --now sensbridge.service
    echo "Installed. Pair a phone with: sudo $name pair"
    ;;
uninstall)
    systemctl disable --now sensbridge.service 2>/dev/null || true
    rm -f "$unit" "/usr/local/bin/$name" /etc/dbus-1/system.d/sensbridge-bluetooth.conf
    systemctl daemon-reload
    echo "Removed. Kept: /etc/sensbridge, /var/lib/sensbridge (keys, recordings), user sensbridge."
    ;;
*) usage ;;
esac
