#!/bin/sh
# Make out/pve-nod.sh, the one file run on the Proxmox host: pve-nod.sh.in with the settings from CONFIG,
# followed by provision.sh, caddy.sh, ports.sh and nodctl as its payload.
#
#   ./build.sh nod-vm.conf
set -eu
conf=$(cd "$(dirname "${1:?usage: build.sh CONFIG (copy nod-vm.conf.example)}")" && pwd)/$(basename "$1")
cd "$(dirname "$0")"
for v in VM_NAME ADMIN_USER NOD_NAME NET_IF CALLERS_FROM ADMIN_FROM; do
    grep -q "^$v=." "$conf" || { echo "$conf has no $v." >&2; exit 1; }
done
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
cp provision.sh caddy.sh ports.sh nodctl "$stage/"
mkdir -p out
{ sed -e "/^#@CONFIG@$/r $conf" -e '/^#@CONFIG@$/d' pve-nod.sh.in
  tar -C "$stage" --owner=0 --group=0 -czf - . | base64 -w 76; } > out/pve-nod.sh
sha256sum out/pve-nod.sh nod-export.sh
