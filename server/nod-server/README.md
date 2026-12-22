<p align="center">
  <img src="../../assets/nod-icon.png" width="180" alt="Nod">
</p>

# nod-server

Accepts cards from agents and services, delivers them to enrolled devices,
stores the signed answers, and hosts the admin panel at `/admin`. One Rust
binary, one SQLite file, one append-only JSONL audit log.

Never expose it directly to the public internet; put it behind a private tunnel
such as Tailscale Serve. For a laptop or small box, start with
[docs/deploy.md](../../docs/deploy.md). The HTTP API is in
[docs/API.md](docs/API.md), and a minimal Python sender in
[examples/issuer.py](examples/issuer.py).

## Run locally

```bash
export NOD_ADMIN_TOKEN="replace-this"
cargo run -p nod-server
curl -s http://127.0.0.1:8767/health
```

The admin panel is at `http://127.0.0.1:8767/admin`. Signing in sets a 12-hour
signed HttpOnly cookie; scripts can use the token as a bearer token.

After the first sign-in with the token, the page offers Touch ID. It needs the
page opened by name over https (or on `localhost`). From then on, adding a device
also needs a touch or the token, so software using a signed-in browser cannot add
one that approves cards.

The admin page is embedded in the binary. To edit it without rebuilding, point
`NOD_ADMIN_HTML_PATH` at the source file and refresh:

```bash
NOD_ADMIN_HTML_PATH=server/nod-server/assets/admin.html cargo run -p nod-server
```

## Configuration

Settings come from built-in defaults, then an optional `NOD_CONFIG` TOML file,
then the environment. An unknown name in the TOML file stops startup.
[config.example.toml](config.example.toml) lists the non-secret settings and
[secrets.example.env](secrets.example.env) the rest. `NOD_ADMIN_TOKEN_FILE` reads
the admin token from a mounted file.

Set `NOD_PUBLIC_URL` when phones reach Nod at a different address from the one the
admin page is opened on. Pairing codes and copied sender settings use it.

## Push to the iPhone app

Set these to have the server push to Apple with your own `.p8` key. Set all of
them or none; without them, devices get updates over the WebSocket while the app
is open, and nothing arrives in the background.

```bash
NOD_APNS_DIRECT_BUNDLE_ID=com.yourname.Boop
NOD_APNS_DIRECT_TEAM_ID=...
NOD_APNS_DIRECT_KEY_ID=...
NOD_APNS_DIRECT_PRIVATE_KEY_PATH=/secrets/AuthKey_....p8
NOD_APNS_DIRECT_ENVIRONMENT=production   # or sandbox for Xcode builds
```

A device reports `notification_delivery.mode = "push"` once it has registered a
token for that bundle ID, and `websocket` otherwise. Creating a card succeeds even
when a push fails; the admin panel shows what happened on each device.

## Docker

The image is built from the repository root, keeps its data under `/data`, and
runs as an unprivileged user:

```bash
docker build -f server/nod-server/Dockerfile -t nod-server:local .
docker run -d --name nod --restart unless-stopped \
  -p 127.0.0.1:8767:8767 \
  -e NOD_ADMIN_TOKEN="$(openssl rand -base64 48)" \
  -v nod-data:/data \
  nod-server:local
```

With Compose, `scripts/nod-compose` creates `secrets/secrets.env` with a random
admin token if there is none, then passes its arguments on:

```bash
scripts/nod-compose up -d --build                     # WebSocket delivery only
scripts/nod-compose --with-apns-direct up -d --build  # push; reports missing values
scripts/nod-dev up -d --build                         # builds from the checkout
```

It writes defaults into the secrets file even for `config` or `ps`. Before
upgrading a real deployment, read the
[upgrade steps](../../docs/deploy.md#upgrade-and-rollback).

## Verify

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test && cargo build
(cd admin-tests && npm ci && npx playwright install chromium && npm test)
scripts/nod-smoke                                      # in-process server
scripts/nod-smoke https://nod.example "$NOD_ADMIN_TOKEN"  # a running one
```

The smoke test enrolls a device, sends a card, receives it over the WebSocket and
signs an answer. Against a running server it creates `smoke-` resources and
removes them on success, leaving one revoked issuer token per run.

## License

[AGPL-3.0](../../LICENSE)
