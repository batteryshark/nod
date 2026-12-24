# Nod on its own VM

A recipe for running Nod alone on a small Debian 13 VM on Proxmox, reachable only over Tailscale, and moving an
existing Docker deployment onto it with its data, devices and issuers intact (no re-pairing).

```
callers, phones, desktops (CALLERS_FROM) --443--> Caddy (tailnet certificate) --> nod-server on 127.0.0.1:8767
admin machine (ADMIN_FROM)       --22, 8444--> sshd (key only) / Caddy --> nod-server, admin panel included
Cloudflare tunnel, optional (outbound only) --> Caddy on 127.0.0.1:8768 --> nod-server   (this is PUBLIC_NAME)
```

Admin paths (`/admin*`, `/api/v1/admin*`) are refused on 443 and on the tunnel; only the admin machine reaches
them, on 8444. Everything else inbound is dropped by nftables. There is no console password: Tailscale is the way in.

| File | What it is |
| --- | --- |
| `nod-vm.conf.example` | every value specific to your setup: names, tailnet addresses, the admin user |
| `build.sh` | makes `out/pve-nod.sh`, the one file you run on the Proxmox host |
| `pve-nod.sh.in` | creates the VM from the Debian 13 cloud image with a cloud-init seed |
| `provision.sh`, `caddy.sh`, `ports.sh` | run inside the VM at first boot: packages, sshd, Tailscale, Caddy, cloudflared, firewall |
| `nodctl` | runs Nod on the VM: import, rehearsal/live mode, channels, issuers, devices, tunnel, allow-list |
| `build-upgrade.sh`, `upgrade` | packs a new `nod-server`; checks, installs or undoes it on the VM |
| `nod-export.sh` | copies a running Nod container (binary, data, secrets, settings) to stdout for `nodctl import` |

Needs: a Proxmox host on your tailnet with `genisoimage`, HTTPS certificates enabled in the tailnet, and a Tailscale
policy that lets your callers reach the VM on 443.

## Build the VM

```sh
cp nod-vm.conf.example nod-vm.conf     # edit it
./build.sh nod-vm.conf
scp out/pve-nod.sh root@proxmox: && ssh -t root@proxmox bash pve-nod.sh
```

It asks for the admin machine's SSH public key and a one-off Tailscale auth key, creates the VM, waits for it to
join the tailnet and removes the seed. `VMID`, `DISK_STORAGE` and `BRIDGE` can be set in the environment.

## Move Nod in

From the admin machine, with `nod-export.sh` beside you. The export streams secrets, so it is piped, never saved.

1. Rehearsal, while the old Nod keeps running. The copy can't send pushes or callbacks, or open any outbound
   connection:

   ```sh
   ssh root@docker-host 'bash -s online' < nod-export.sh | ssh nod-admin@nod 'sudo nodctl import rehearsal'
   ```

   Check `https://NOD_NAME/health`, and `sudo nodctl list` for channels, issuers and devices.

2. Cutover. This stops the old container (its data stays where it is) and imports the final copy live:

   ```sh
   ssh root@docker-host 'bash -s stop' < nod-export.sh | ssh nod-admin@nod 'sudo nodctl import live'
   ```

3. Point callers at `https://NOD_NAME`, and the Nod apps' server setting too. Devices keep their pairing.

To go back: `sudo nodctl off` on the VM, then start the old container again.

The import keeps the old container's exact `nod-server`, so it must run on Debian 13.

## Update

```sh
ssh nod-admin@nod sudo nodctl update           # the newest release; or: nodctl update v2.1.0
```

It checks the download against the release's `SHA256SUMS`, tries the new version on a copy of the data, backs up, and
upgrades. If Nod doesn't answer afterwards, the old version and its data come back by themselves. If a device would have to
pair again, it stops and says so.

`sudo nodctl undo` puts the old version and its data back later, and sets newer cards aside.

### A build of your own

Pack a `nod-server` built for Debian 13 (glibc 2.41 or older) with the scripts, then try it on a copy of the data:

```sh
./build-upgrade.sh path/to/nod-server
ssh nod-admin@nod 'tar xz && sudo nod-upgrade/upgrade check' < out/nod-upgrade.tgz
```

`check` changes nothing. It lists each device and sender, and puts in capitals what needs you first. Then:

```sh
ssh nod-admin@nod sudo nod-upgrade/upgrade go      # Nod is away for a few seconds
```

`go` keeps a full copy in `/var/backups/nod`, secrets included, and goes back by itself if Nod doesn't answer.

On a VM built before v2.0.0, also update Caddy once, so the connections to Nod get post-quantum key exchange:

```sh
ssh nod-admin@nod sudo sh -s < caddy.sh
openssl s_client -connect NOD_NAME:443 -groups X25519MLKEM768 </dev/null | grep group    # OpenSSL 3.5 or later
```

## Issuers and channels

`sudo nodctl new-issuer NAME CHANNEL` makes an issuer that can post only to `CHANNEL`; the token is printed once.
Nod enforces the channel in an issuer's scope, and a card that names no channel goes to `default`, so an issuer
limited to another channel can't post there.

## Public name (optional)

Create a remotely managed Cloudflare tunnel with a public hostname `PUBLIC_NAME` routed to `http://127.0.0.1:8768`,
then run `sudo nodctl tunnel` (live mode only) and paste its token. If Cloudflare's bot protection is on, scripted
callers need their own `User-Agent`: Python's default `Python-urllib/…` is refused (error 1010).
