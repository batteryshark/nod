#!/bin/sh
# Pack out/nod-upgrade.tgz: a nod-server built for Debian 13, with the scripts that install it on the VM.
#
#   ./build-upgrade.sh NOD_SERVER
set -eu
bin=${1:?usage: build-upgrade.sh NOD_SERVER}
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/nod-upgrade"
install -m 755 "$bin" "$stage/nod-upgrade/nod-server"
cd "$(dirname "$0")"
install -m 755 upgrade nodctl "$stage/nod-upgrade/"
install -m 644 ports.sh "$stage/nod-upgrade/"
mkdir -p out
tar -C "$stage" --owner=0 --group=0 -czf out/nod-upgrade.tgz nod-upgrade
sha256sum out/nod-upgrade.tgz
