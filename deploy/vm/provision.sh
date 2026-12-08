#!/usr/bin/env bash
# Provision the Nod VM. Runs once as root from cloud-init, from the payload of pve-nod.sh, then the VM reboots.
# It installs the pieces and the firewall; Nod itself arrives later with `nodctl import`, piped from the old host.
set -euo pipefail
. /etc/nod/build.env
HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
CLOUDFLARED_DEB_URL=https://github.com/cloudflare/cloudflared/releases/download/2026.12.0/cloudflared-linux-amd64.deb
CLOUDFLARED_DEB_SHA256=463f9762f77350d19cccfa2e8a518f7d69465af9532ef68427c6d1f740c5417d

echo "==> packages"
export DEBIAN_FRONTEND=noninteractive
apt-get update -q
apt-get install -y -q --no-install-recommends nftables caddy ca-certificates curl libssl3t64 python3 openssl
systemctl disable -q --now caddy-api.service 2>/dev/null || true

echo "==> sshd: keys only, no root"
cat > /etc/ssh/sshd_config.d/10-nod.conf <<EOF
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitRootLogin no
AllowUsers $ADMIN_USER
X11Forwarding no
EOF
chmod 644 /etc/ssh/sshd_config.d/10-nod.conf

echo "==> Tailscale"
if ! command -v tailscale >/dev/null; then
    curl -fsSL https://pkgs.tailscale.com/stable/debian/trixie.noarmor.gpg -o /usr/share/keyrings/tailscale-archive-keyring.gpg
    curl -fsSL https://pkgs.tailscale.com/stable/debian/trixie.tailscale-keyring.list -o /etc/apt/sources.list.d/tailscale.list
    chmod 644 /usr/share/keyrings/tailscale-archive-keyring.gpg /etc/apt/sources.list.d/tailscale.list
    apt-get update -q
    apt-get install -y -q --no-install-recommends tailscale
fi
if [ -n "${TS_AUTHKEY_FILE:-}" ] && [ -s "$TS_AUTHKEY_FILE" ]; then
    tailscale up --auth-key="file:$TS_AUTHKEY_FILE" --hostname="$(hostname)" || echo "!! tailscale up failed; run 'sudo tailscale up' on the console"
    shred -u "$TS_AUTHKEY_FILE"
    # cloud-init keeps its own copy of the seed, auth key included.
    shred -u /var/lib/cloud/instances/*/user-data.txt* /var/lib/cloud/instances/*/cloud-config.txt 2>/dev/null || true
else
    echo "!! no auth key: this VM is not on the tailnet and has no console password; rebuild it with pve-nod.sh"
fi

echo "==> cloudflared $CLOUDFLARED_DEB_URL"
curl -fsSL -o /root/cloudflared.deb "$CLOUDFLARED_DEB_URL"
echo "$CLOUDFLARED_DEB_SHA256  /root/cloudflared.deb" | sha256sum -c --quiet -
apt-get install -y -q /root/cloudflared.deb
rm -f /root/cloudflared.deb
# The tunnel token arrives at cutover with `nodctl tunnel`; until then the unit has nothing to run.
cat > /etc/systemd/system/nod-tunnel.service <<'EOF'
[Unit]
Description=Cloudflare tunnel for Nod's public name (token from nodctl tunnel)
After=network-online.target caddy.service
Wants=network-online.target
ConditionPathExists=/etc/nod/tunnel.env

[Service]
EnvironmentFile=/etc/nod/tunnel.env
ExecStart=/usr/bin/cloudflared --no-autoupdate tunnel run
User=cloudflared
DynamicUser=yes
Restart=on-failure
RestartSec=5

[Install]
WantedBy=multi-user.target
EOF

echo "==> nod user, directories, service"
id nod >/dev/null 2>&1 || useradd --system --user-group --shell /usr/sbin/nologin --home-dir /var/lib/nod nod
install -d -o nod -g nod -m 700 /var/lib/nod
install -d -o root -g root -m 755 /etc/nod
install -d -o root -g caddy -m 750 /etc/nod/tls
[ -f /etc/nod/mode ] || echo rehearsal > /etc/nod/mode
cat > /etc/systemd/system/nod.service <<'EOF'
[Unit]
Description=Nod server
After=network-online.target
Wants=network-online.target
ConditionPathExists=/usr/local/bin/nod-server
ConditionPathExists=/etc/nod/nod.env

[Service]
User=nod
Group=nod
WorkingDirectory=/var/lib/nod
EnvironmentFile=/etc/nod/nod.env
ExecStart=/usr/local/bin/nod-server
Restart=on-failure
RestartSec=3
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
ReadWritePaths=/var/lib/nod
PrivateTmp=yes

[Install]
WantedBy=multi-user.target
EOF
install -m 755 "$HERE/nodctl" /usr/local/sbin/nodctl
install -m 644 "$HERE/ports.sh" /etc/nod/ports.sh

echo "==> tailnet certificate, renewed weekly"
cat > /etc/systemd/system/nod-cert.service <<'EOF'
[Unit]
Description=Fetch or renew the tailnet TLS certificate for Nod
After=tailscaled.service network-online.target
Wants=network-online.target

[Service]
Type=oneshot
ExecStart=/usr/local/sbin/nodctl cert
EOF
cat > /etc/systemd/system/nod-cert.timer <<'EOF'
[Unit]
Description=Renew Nod's tailnet certificate

[Timer]
OnBootSec=2min
OnUnitActiveSec=7d
Persistent=true

[Install]
WantedBy=timers.target
EOF
systemctl daemon-reload
systemctl enable -q nod.service nod-tunnel.service nod-cert.timer caddy
nodctl cert || true

echo "==> openings"
. /etc/nod/ports.sh
apply_ports

echo "==> provisioned; rebooting into the firewall"
