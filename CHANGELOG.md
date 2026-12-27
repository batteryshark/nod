# Changelog

## v2.3.1 - 2026-12-27

Full notes: [docs/release-notes/v2.3.1.md](docs/release-notes/v2.3.1.md)

- On Mac, answering or dismissing a card clears the detail pane until reopened from Handled.
- Only the apps change.

## v2.3.0 - 2026-12-25

Full notes: [docs/release-notes/v2.3.0.md](docs/release-notes/v2.3.0.md)

- A card turns red, and says why, when something on it doesn't add up.
- A tap counts when the list changes under your finger, and only for what you pressed.
- A broken or huge card can't stop the app, and a link opens one address.
- Only the apps change.

## v2.2.0 - 2026-12-25

Full notes: [docs/release-notes/v2.2.0.md](docs/release-notes/v2.2.0.md)

- **Breaking for senders:** an approve label starts with "Approve", a reject label with "Reject".
- Nod keeps trying to deliver an alert while its card waits.
- Alerts stay when the app can't load, and spell out invisible characters.

## v2.1.1 - 2026-12-24

Full notes: [docs/release-notes/v2.1.1.md](docs/release-notes/v2.1.1.md)

- The number on the iPhone's icon stays right while Nod is closed.
- Cards show all their text, and buttons say whether they approve or reject.
- A `dedupe_key` never returns a different card that waits for an answer.

## v2.1.0 - 2026-12-24

- **Security:** only an admin puts someone in a channel. Before, anyone paired with the server could join any channel.
- **Admin page**: add and edit channels from the sidebar, move senders, manage people, pick emoji from a list, and send a test
  card that asks for an approval.
- **App**: older handled cards, and opening Nod when the Mac starts.
- A card can link to a conversation in OpenChamber.

Full notes: [docs/release-notes/v2.1.0.md](docs/release-notes/v2.1.0.md)

## v2.0.1 - 2026-12-24

The first published v2.

- **New app** for iPhone and Mac with one shared interface. Approving or rejecting takes Face ID, Touch ID or the device's
  password.
- **Updates**: the Mac app and the VM recipe install a new release themselves.
- **New admin page**: one page that says what's broken and how to fix it.
- **Breaking:** approvals and refusals carry two signatures, P-256 and ML-DSA-65, over the card's own text. Every device
  pairs again, and `keys.json` must be replaced wherever `nod-verify` runs.
- **Breaking:** a token belongs to one channel and decides where its cards go.
- **Removed:** the Windows/Linux and terminal apps, the APNs relay, callbacks, typed values, NATS publication, session origin,
  the risk advisor and App Attest.

Full notes: [docs/release-notes/v2.0.1.md](docs/release-notes/v2.0.1.md)

## v1.2.4 - 2026-10-27

- Admin tables show 20 rows per page (10 on narrow screens) instead of 3 to 5.

Full notes: [docs/release-notes/v1.2.4.md](docs/release-notes/v1.2.4.md)

## v1.2.3 - 2026-10-26

- macOS/iOS: background connection failures appear in server status and clear
  after successful recovery, without opening an alert.
- Explicit action failures and invalid-session alerts remain visible. iOS
  background fetch reports the refresh outcome independently of pending alerts.
- Recovery tests now wait for startup completion and cover overlapping refreshes.

Full notes: [docs/release-notes/v1.2.3.md](docs/release-notes/v1.2.3.md)

## v1.2.2 - 2026-10-25

- macOS: right-click a sidebar request to acknowledge an informational card or
  choose a safe ordinary answer. Destructive, text-required and value-card
  answers remain in the detail view.
- Menu answers use the existing rendered-digest signing and receipt path,
  with stale-request, server-switch and duplicate-submission guards.

Full notes: [docs/release-notes/v1.2.2.md](docs/release-notes/v1.2.2.md)

## v1.2.1 - 2026-10-25

- See [docs/release-notes/v1.2.1.md](docs/release-notes/v1.2.1.md).

## Unreleased

- iOS: the connection status is a navigation-bar indicator instead of a bottom
  bar that covered the tab bar and request controls.
- iOS/macOS: request detail header puts the status badge above a full-width
  title with one metadata block; the iOS bar shows the channel, not a cut-off
  copy of the title.

## v1.2.0

- Security: every client signs the digest of the request the user saw; a
  signing key is mandatory at enrollment and every device decision carries a
  verified signature; no approve/reject from notifications on any platform.
- `nod-verify` CLI and `nod_proto::verify_decision_receipt` check a receipt
  offline against device keys pinned from the admin device list, which now
  exposes `signing_key_id` and `signing_public_key`.
- The sync WebSocket authenticates with the `Authorization` header only; 1.1.x
  clients get 401 and must be updated with the server.
- Admin cookie `Secure` behind TLS, delayed failed admin logins, uniform
  enrollment codes, http(s)-only link/image URLs, 0700/0600 data and audit files.
- Request digests collapsed: ordinary cards issue `nod-request-v1` with
  `nod-decision-v1`, value cards `nod-request-v2` with `nod-decision-v2`;
  older encoders stay verification-only and already-issued cards keep working.
- New Nod mascot app icon across iOS, macOS and the desktop app, with a
  matching menu-bar and tray glyph (the unpublished 1.1.1 refresh).

Full notes: [docs/release-notes/v1.2.0.md](docs/release-notes/v1.2.0.md)

## v1.1.0

- Committed lifecycle outbox with optional NATS publishing, durable callback
  retries, leased push recovery, and live-update resynchronization.
- Desktop-first Inset admin, searchable revoked-token log and bundled emoji
  picker; fixes for select-subscribed, logout cleanup and partial membership saves.
- Inset Inbox for iOS and macOS, with scrollable access to every answer option.
- One optional defaulted choice, number, date or UTC-minute answer value plus
  notes, bound into a versioned signed decision; ordinary signing bytes preserved.
- TUI choice editing and safe updated-app guidance for unsupported value cards.

- macOS recovers from transient gateway errors on safe GET requests, coalesces
  foreground refreshes, and keeps Dock badges updated without replaying decisions.
- macOS Pending Only clears filtered-out details; informational requests stay
  pending while reading and acknowledge only on explicit navigation away when enabled.
- Apple deployment docs explain direct ad-hoc installation and signing renewal
  without uninstalling or losing enrollment.

Full notes: [docs/release-notes/v1.1.0.md](docs/release-notes/v1.1.0.md)

## v1.0.1 - maintenance release

- APNs relay provider tokens are cached and reused so Apple no longer rejects
  bursts of pushes with `429 TooManyProviderTokenUpdates`.
- macOS keeps realtime sync serviced while Nod lives in the menu bar, so new
  requests can arrive without refocusing the app.
- README now includes macOS, Windows, and TUI screenshots from the v1 release
  verification pass.

Full notes: [docs/release-notes/v1.0.1.md](docs/release-notes/v1.0.1.md)

## v1.0.0 — first public release

- Self-hosted decision server: structured requests, channels, multi-user /
  multi-device enrollment, shared and per-user resolution, expiration,
  cancellation, dedupe, callbacks, audit logs, embedded admin panel.
- Decisions signed on-device with P-256 keys (Secure Enclave on Apple
  hardware), verified against the immutable request snapshot, with nonce
  replay rejection.
- Clients: native macOS app (notarized DMG), iOS via TestFlight, Windows
  desktop app (Tauri, zipped unsigned exe), terminal UI.
- Apple push via an in-process APNs route or a credential-isolating mTLS
  relay; WebSocket sync + local notifications everywhere else.
- Self-contained server binaries for macOS/Linux/Windows and a Docker image
  on GHCR.

Full notes: [docs/release-notes/v1.0.0.md](docs/release-notes/v1.0.0.md)
