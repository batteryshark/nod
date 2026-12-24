<p align="center">
  <img src="assets/nod-banner.jpg" width="100%" alt="Nod: agentic approvals">
</p>

# Nod

**Your agents ask. You answer from your phone or your Mac. The answer comes back signed.**

Nod is a self-hosted approval service for personal agents, automations and scripts. When something needs a
decision, it sends a card. The card reaches your devices, you pick an answer, and the program that asked can check,
without trusting the server, that you really gave it.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/screens/hero-dark.png">
    <img src="assets/screens/hero-light.png" width="100%" alt="Nod on a Mac and an iPhone. The Mac shows channels, a list of cards and an open approval with a chart. The iPhone shows the same list.">
  </picture>
</p>

## What a card can do

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/screens/cards-dark.png">
    <img src="assets/screens/cards-light.png" width="100%" alt="Three iPhone screens: an approval with a picture and a command, the same card's other answers, and a question with a recommended choice.">
  </picture>
</p>

- **Show the whole story.** Markdown with pictures, tables, checklists, commands with a Copy button, facts and links.
- **Offer real answers.** Approve and Reject, or any choices you like, each with a description, a "Recommended" mark, or
  room to type a reply.
- **Just say something.** A card with no choices is an alert. Opening it clears it on every device.
- **Expire.** A card can carry a deadline, and a retry never sends it twice.

## Why not a chat message?

A chat message can't tell your script who answered, whether they saw the version you sent, or whether the answer came
too late. A Nod card has a fixed text, a fixed list of answers, a deadline and one recorded result.

- **Only you can approve or reject.** Both take Face ID, Touch ID or your device's password, enforced by the Secure Enclave.
  An agent that can click on your screen can't approve its own request. Clearing and ordinary choices never ask.
- **What you saw is what you signed.** The server writes each card once, as text. Your device shows that text and signs
  exactly that text.
- **Check it yourself.** `nod-verify` checks a signed approval or refusal offline, against keys you pinned. A dishonest server can't
  forge one. Each carries two signatures, P-256 and the post-quantum ML-DSA-65, and both must hold.
- **A channel per thing.** Every sender's token belongs to one channel, so a script can't post anywhere else, and you can
  mute one on one device.

## Quickstart

The server is one program and one SQLite file. Get it from the
[latest release](https://github.com/batteryshark/nod/releases/latest):

```bash
tar -xzf nod-server-*.tar.gz
umask 077
mkdir -p nod-data
[ -s nod-data/admin-token ] || openssl rand -hex 24 > nod-data/admin-token
cat nod-data/admin-token
NOD_ADMIN_TOKEN="$(cat nod-data/admin-token)" ./nod-server
```

Open `http://localhost:8767/admin` and sign in with that token. Then:

1. Choose **Add device** and pair the app with the code it shows. On a phone, use an address the phone can reach, not
   `localhost`.
2. Choose **Add sender** and copy its token.
3. Send a card:

```bash
curl http://localhost:8767/api/v1/requests \
  -H "Authorization: Bearer $NOD_TOKEN" -H "Content-Type: application/json" \
  -d '{
    "title": "Deploy version 42?",
    "body_markdown": "The canary has been **healthy for 30 minutes**.",
    "options": [
      { "id": "approve", "label": "Approve", "kind": "approve" },
      { "id": "later", "label": "Ask me tonight", "kind": "custom", "description": "Nothing ships until then." },
      { "id": "reject", "label": "Reject", "kind": "reject" }
    ]
  }'
```

4. Wait for the answer:

```bash
curl "http://localhost:8767/api/v1/requests/$REQUEST_ID/wait?timeout_seconds=55" -H "Authorization: Bearer $NOD_TOKEN"
```

Before acting on an approval that matters, [verify it](docs/deploy.md#verifying-a-decision). Running Nod for good, with
Docker, at login or over Tailscale, is in the [deployment guide](docs/deploy.md). There is also a
[recipe for its own small VM](deploy/vm/README.md).

## The apps

| | |
| --- | --- |
| **Mac** (macOS 26) | The signed `.dmg` on the [release page](https://github.com/batteryshark/nod/releases/latest) |
| **iPhone** (iOS 26) | [Build it](client/nod-apple/README.md) with your own Apple developer account. Apple delivers background alerts only from an app's own team, so your server needs your own push key |

Both show [the same interface](client/app/README.md), which ships inside the app. A small native shell holds the keys,
asks for Face ID and shows alerts. Another platform needs only another shell.

## The admin page

What's broken and how to fix it comes first. Then every card and what happened to it on each device.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/screens/admin-dark.png">
    <img src="assets/screens/admin-light.png" width="100%" alt="The admin page: channels with their senders on the left, problems and cards in the middle, and one card's history on the right.">
  </picture>
</p>

## Post-quantum ready

<a href="docs/crypto-agility-report-v2.0.0.pdf"><img src="assets/pqc-ready.jpg" alt="A parody certification seal reading Post Quantum Ready, with a cat in a tinfoil hat" width="150" align="right"></a>

Nod is post-quantum ready. We have a badge and everything.

The less funny version: every approval and refusal needs an ML-DSA-65 signature from a key in the Secure Enclave, next to a P-256 one.
The server's connection to Apple prefers X25519MLKEM768, so an alert recorded today stays unreadable. The verifier agrees
with all 225 published ML-DSA-65 test vectors we ran, from NIST and Wycheproof. The scores, the evidence
and what still depends on Apple are in the [cryptographic agility report](docs/crypto-agility-report-v2.0.0.pdf).

## For agents

[`agent-skills`](agent-skills/README.md) teaches a coding agent to set up a server and to write good cards.

## What's in here

| | |
| --- | --- |
| `server/nod-server` | The server and its admin page ([API](server/nod-server/docs/API.md)) |
| `client/app` | The interface the apps share |
| `client/nod-apple` | The iPhone and Mac shell |
| `tools/nod-verify` | Checks a signed approval or refusal offline |
| `nod-proto` | Card and answer types, and [signing](docs/signing.md) |
| `deploy/vm` | Nod on its own VM, with safe upgrades |

[How it fits together](docs/architecture.md) covers the design. To run the tests, with stable Rust and Node 24.8 or later:

```bash
cargo test --workspace --locked
cargo build -p nod-server -p nod-verify
(cd server/nod-server/admin-tests && npm ci && npx playwright install chromium && npm test)
(cd client/app/tests && npm ci && npx playwright install chromium && npm test)
```

## License

[AGPL-3.0](LICENSE). Host it freely. If you run a modified Nod as a service for others, share your changes.
