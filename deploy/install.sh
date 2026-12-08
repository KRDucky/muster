#!/bin/sh
# Installs or upgrades Muster from this release tarball (Linux, systemd).
#   sudo ./install.sh
# Installs muster-server and muster-indexer to /usr/local/bin, the service
# to /etc/systemd/system/muster.service, and creates the muster user,
# /var/lib/muster and /etc/muster/muster.env (never overwritten).
# On an upgrade a running service is restarted; otherwise nothing is started.
set -eu

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
bindir=/usr/local/bin
etc=/etc/muster
data=/var/lib/muster
unit=/etc/systemd/system/muster.service

[ "$(id -u)" -eq 0 ] || { echo "Run as root: sudo $0" >&2; exit 1; }
command -v systemctl >/dev/null || { echo "systemd is required" >&2; exit 1; }
# The binary answers an unknown argument with its usage line, touching
# nothing; anything else means the loader refused it.
case "$(cd / && "$here/bin/muster-server" --installer-check 2>&1 || true)" in
    *"Usage: muster-server"*) ;;
    *)
        echo "This muster-server does not run on this system ($(uname -m)). Supported:" \
             "Debian 12 and 13, Ubuntu 24.04, 26.04 and 26.10, Fedora 44 and 45." >&2
        exit 1
        ;;
esac

if ! id muster >/dev/null 2>&1; then
    useradd --system --home-dir "$data" --shell /usr/sbin/nologin muster
fi
install -d -m 0750 -o muster -g muster "$data" "$data/media"
install -d -m 0750 -o root -g muster "$etc"

was_running=false
systemctl is-active --quiet muster && was_running=true

install -m 0755 "$here/bin/muster-server" "$here/bin/muster-indexer" "$bindir/"
install -m 0644 "$here/muster.service" "$unit"
if [ ! -e "$etc/muster.env" ]; then
    install -m 0640 -o root -g muster "$here/muster.env.example" "$etc/muster.env"
    created_env=true
else
    created_env=false
fi
systemctl daemon-reload

echo "Installed muster-server and muster-indexer to $bindir."
if $was_running; then
    systemctl restart muster
    echo "Restarted the running service."
elif $created_env; then
    cat <<NEXT
Next:
  1. Edit $etc/muster.env (database, public URL, media address).
  2. sudo systemctl enable --now muster
  3. sudo -u muster sh -c 'set -a; . $etc/muster.env; exec $bindir/muster-server create-admin'
  4. Put a TLS proxy in front of 127.0.0.1:8780 and open UDP 40000-40999.
NEXT
else
    echo "Start it with: sudo systemctl enable --now muster"
fi
