#!/bin/sh
# Install or update Caddy from its own repository. Debian 13's is too old for post-quantum key exchange (X25519MLKEM768),
# without which a recording of today's cards could be read once quantum computers are good enough.
# provision.sh runs this on a new VM. On one built before v2.0.0:  ssh nod-admin@nod sudo sh -s < caddy.sh
set -eu
export DEBIAN_FRONTEND=noninteractive
curl -fsSL https://dl.cloudsmith.io/public/caddy/stable/gpg.key -o /usr/share/keyrings/caddy-stable.asc
echo 'deb [signed-by=/usr/share/keyrings/caddy-stable.asc] https://dl.cloudsmith.io/public/caddy/stable/deb/debian any-version main' \
    > /etc/apt/sources.list.d/caddy.list
chmod 644 /usr/share/keyrings/caddy-stable.asc /etc/apt/sources.list.d/caddy.list
{ apt-get update -q && apt-get install -y -q --no-install-recommends -o Dpkg::Options::=--force-confold caddy; } > /var/log/nod-caddy.log 2>&1 \
    || { tail -5 /var/log/nod-caddy.log; exit 1; }
echo "Caddy $(caddy version | cut -d' ' -f1)"
