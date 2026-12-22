#!/usr/bin/env bash
# The Nod VM's openings and its local proxy. Sourced as root by provision.sh and nodctl, after /etc/nod/build.env.
#
#   from CALLERS_FROM (tailnet: machines that send cards, phones and desktops running a Nod app):
#        443  -> Caddy, TLS with the tailnet certificate -> Nod on 127.0.0.1:8767, admin paths refused
#                (/admin itself points a browser to 8444, which only ADMIN_FROM can open)
#   from ADMIN_FROM (one admin machine):
#        22   -> sshd, key only
#        8444 -> Caddy, TLS -> Nod, admin panel included
#   cloudflared (outbound only) -> Caddy on 127.0.0.1:8768 -> Nod, admin paths refused; this is PUBLIC_NAME
#
# Everything else inbound is dropped. Tailscale's own tables are left alone. In rehearsal mode the nod user
# may open no outbound connection, so a copied queue can't reach APNs, NATS or a callback.

NOD_PORT=8767
TUNNEL_PORT=8768
CARD_PORT=443
ADMIN_PUBLIC_PORT=8444
TLS_DIR=/etc/nod/tls

rules_from() {  # ADDRESSES PORTS
    local a fam
    for a in ${1//,/ }; do
        case $a in *:*) fam=ip6;; *) fam=ip;; esac
        echo "    iifname \"$NET_IF\" $fam saddr $a tcp dport { $2 } accept"
    done
}

apply_ports() {
    local mode
    mode=$(cat /etc/nod/mode 2>/dev/null || echo rehearsal)
    {
        echo '#!/usr/sbin/nft -f'
        echo 'table inet nod'
        echo 'delete table inet nod'
        echo 'table inet nod {'
        echo '  chain input {'
        echo '    type filter hook input priority 0; policy drop;'
        echo '    ct state established,related accept'
        echo '    iif lo accept'
        echo '    meta l4proto { icmp, ipv6-icmp } accept'
        echo '    udp dport { 68, 546, 41641 } accept'
        rules_from "$CALLERS_FROM" "$CARD_PORT"
        rules_from "$ADMIN_FROM" "22, $ADMIN_PUBLIC_PORT"
        echo '  }'
        echo '  chain forward { type filter hook forward priority 0; policy drop; }'
        echo '  chain output {'
        echo '    type filter hook output priority 0; policy accept;'
        [ "$mode" = live ] || echo '    oif != lo meta skuid "nod" ct state new drop'
        echo '  }'
        echo '}'
    } > /etc/nftables.conf
    chmod 644 /etc/nftables.conf
    nft -c -f /etc/nftables.conf
    systemctl enable -q nftables
    systemctl restart nftables

    # Admin paths, as Nod routes them. Caddy's path matcher ignores case, so /ADMIN is refused too.
    cat > /etc/caddy/Caddyfile <<EOF
{
	admin off
	auto_https off
}

(nod) {
	@page path /admin /admin/
	redir @page https://$NOD_NAME:$ADMIN_PUBLIC_PORT/admin
	@admin path /admin /admin/* /api/v1/admin /api/v1/admin/*
	respond @admin 404
	reverse_proxy 127.0.0.1:$NOD_PORT
}

https://$NOD_NAME:$CARD_PORT {
	tls $TLS_DIR/nod.crt $TLS_DIR/nod.key
	import nod
}

https://$NOD_NAME:$ADMIN_PUBLIC_PORT {
	tls $TLS_DIR/nod.crt $TLS_DIR/nod.key
	reverse_proxy 127.0.0.1:$NOD_PORT
}

http://:$TUNNEL_PORT {
	bind 127.0.0.1
	@admin path /admin /admin/* /api/v1/admin /api/v1/admin/*
	respond @admin 404
	reverse_proxy 127.0.0.1:$NOD_PORT {
		header_up X-Forwarded-Proto https
	}
}
EOF
    chmod 644 /etc/caddy/Caddyfile
    caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile >/dev/null 2>&1 || caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile
    systemctl restart caddy
}
