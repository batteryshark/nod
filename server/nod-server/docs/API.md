# Nod API

Protected JSON endpoints use `Authorization: Bearer <token>`. Admin endpoints
also accept the signed `nod_admin_session` cookie set by `/admin/session`.

Token types:

- Admin token: configured by `NOD_ADMIN_TOKEN`.
- Issuer token: created by the admin API; used by agents/services to create
  requests, read decisions, and optionally cancel their own pending requests.
- Device token: returned by `/api/v1/enroll`; used by native clients for
  transport authentication.

## Bootstrap

```bash
export NOD_ADMIN_TOKEN="replace-this"
cargo run -p nod-server
```

Create an issuer token:

```bash
curl -sS -X POST http://127.0.0.1:8767/api/v1/admin/issuer-tokens \
  -H "Authorization: Bearer $NOD_ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"name":"agents","scopes":["requests:write","requests:read"]}'
```

Create an enrollment code:

```bash
curl -sS -X POST http://127.0.0.1:8767/api/v1/admin/users/owner/enrollment-codes \
  -H "Authorization: Bearer $NOD_ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"expires_in_seconds":600}'
```

Enroll a device with a decision signing key:

```json
{
  "code": "ABCDEFGH",
  "device_name": "iPhone",
  "platform": "ios",
  "native_app_id": "com.batteryshark.Boop",
  "push_provider": "apple_apns",
  "push_token": "provider-token",
  "signing_key": {
    "key_id": "device-key-id",
    "algorithm": "p256_mldsa65_v1",
    "public_key": "base64url-composite-public-key"
  },
  "attestation": {
    "provider": "apple_app_attest",
    "key_id": "app-attest-key-id",
    "attestation_object": "base64url-cbor-attestation-object"
  }
}
```

`signing_key` is required: enrollment without one returns 400 and leaves the
code unused. Every device decision must carry a signature verified under the
key registered at enrollment; there is no unsigned path, and a device row that
lacks a key cannot decide. The enrollment response and `/api/v1/users/me/devices`
return `signing_key_id` and `signing_public_key` for each device, and so does the
admin device list — public material, meant to be pinned by agents (see
[Verifying a decision](#verifying-a-decision)).

`attestation` is optional. When Apple App Attest is configured, the server
verifies it in report-only mode during enrollment and stores only a sanitized
summary: provider, status, key id, app identity, verification time, future
assertion key material, counter, receipt hash, and failure reason. Raw
attestation objects are never stored. Unsupported platforms and clients that
omit attestation can still enroll.

Configure Apple App Attest explicitly:

```toml
[device_attestation.apple_app_attest]
mode = "report_only"
team_id = "YOUR_TEAM_ID"
bundle_ids = ["com.batteryshark.Boop"]
environment = "production"
```

TestFlight, App Store, and Apple Developer Enterprise Program distributions
operate in the production App Attest environment, so paired release builds should
be verified against `production`.

`native_app_id` is required whenever `push_provider` and `push_token` are
present. For Apple APNs it must be the bundle id/APNs topic, such as
`com.batteryshark.Boop`.

Device-facing responses from `/api/v1/enroll`, `/api/v1/users/me`, and the
WebSocket `hello` envelope include required notification delivery metadata:

```json
{
  "notification_delivery": {
    "mode": "push"
  }
}
```

`mode` is either `push` or `websocket`. `push` means this iOS/watchOS device
has a usable token and a matching configured APNs provider/bundle route. `websocket` means clients should present `created` WebSocket sync
events as local notifications while connected. APNs routing is transparent to
device clients.

### Sync WebSocket

`GET /api/v1/sync` upgrades to the device sync stream. The device token is sent
in the upgrade request's `Authorization: Bearer <device token>` header, the
same way as every other device call. A URL query parameter is not accepted: a
missing or invalid header is a `401` before the upgrade, so the long-lived device
credential never appears in proxy, access, or browser-history logs.

```bash
websocat -H "Authorization: Bearer $NOD_DEVICE_TOKEN" ws://127.0.0.1:8767/api/v1/sync
```

The first frame is the `hello` envelope above. Clients that cannot set upgrade
headers must be updated; there is no fallback.

## Requests

Create a decision request:

```bash
curl -sS -X POST http://127.0.0.1:8767/api/v1/requests \
  -H "Authorization: Bearer $NOD_ISSUER_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "channel_id":"default",
    "title":"Approve deploy",
    "summary":"Production deploy is waiting",
    "body_markdown":"**Production** deploy needs approval.",
    "notification":{
      "redact":true,
      "title":"Nod",
      "body":"Open Nod to review this request."
    },
    "dedupe_key":"deploy:prod:42",
    "options":[
      {"id":"approve","label":"Approve","kind":"approve"},
      {"id":"approve_notes","label":"Approve with notes","kind":"approve_with_text","text_placeholder":"Notes"},
      {"id":"reject","label":"Reject","kind":"reject"}
    ]
  }'
```

`notification` is optional and controls APNs and current clients' local alert
presentation. Without it, previews use the title and summary, with a safe body
fallback for title-only requests. With `"redact": true`, previews use the
provided notification title/body, or generic defaults when omitted. Images and
request details are suppressed in redacted native alerts; full content remains
in the authenticated inbox. Personal device `hide_content` overrides even the
issuer's supplied preview text.

The `request.signing` context carries the versioned request digest the server
issues. Ordinary cards pair `nod-request-v1` with `nod-decision-v1`; cards with
an `answer_field` pair `nod-request-v2` with `nod-decision-v2`:

```json
{
  "version": "nod-request-v1",
  "recipients_commitment": "64-character-sha256-hex",
  "request_digest": "64-character-sha256-hex"
}
```

Clients independently recompute the digest over the visible immutable content
and salted recipient commitment before signing; they must reject an unknown
context version or a mismatch. The server's secret per-request salt prevents
guessing hidden recipient IDs from the commitment. Issuer/admin full responses
and single-recipient views also retain the top-level
`request.request_digest` for backward compatibility; it is the frozen legacy
line-snapshot value, unchanged from v1.1.0. Multi-recipient device projections
omit it, which otherwise allows guessing hidden recipient IDs. Historical
receipts that bound it, or the old `nod-request-v2` / `nod-request-v3` tags,
remain verifiable: the server recomputes the candidate digests for the card's
content and accepts a matching one. See
[the signing note](../../../docs/signing.md) and the canonical implementations
in [`nod-proto/src/signing.rs`](../../../nod-proto/src/signing.rs).

`recipients` explicitly targets users even when they have unsubscribed from the
channel. When omitted, Nod targets the current subscribers. `decision_resolution`
can be `shared` (one decision resolves the request) or `per_user` (each recipient
resolves their own copy). Device views hide other recipients and per-user
receipts.

Use an optional `idempotency_key` for retries after an uncertain HTTP response.
It is 1–128 bytes, scoped to the issuer and channel, and returns the same request
even after resolution or cancellation. Reusing it with changed parsed content
returns 409. Its record survives until the request is removed by retention or
channel deletion. `dedupe_key` retains its separate pending-only behavior.
Both fields are accepted by `/api/v1/admin/test-requests`.

Requests may include `callback_url`; accepted answers atomically queue an unsigned,
retryable wake-up with a frozen legacy cumulative payload. Do not treat the callback
payload as proof of approval; read or wait through the authenticated endpoint,
then run the decision through [`nod-verify`](#verifying-a-decision) with your
pinned keys before acting.
The unchanged body contains `request_id`, `channel_id`, `status`, `decision`,
`decisions`, and `decision_resolution`. `Nod-Delivery-Id`, `Nod-Event-Id`, and
`Nod-Request-Revision` headers remain stable across retries; receivers must
durably deduplicate deliveries to avoid repeated external effects. See
[callback policies](../../../docs/deploy.md#callback-audit-and-delivery-policies).

### Integration events and origin

Create optionally accepts server-only `origin` with `session`, `directory`, and
optional `reference`. It is not part of native DTOs or signing bytes. Validation
requires a nonempty `ses_`-prefixed session (more than four, at most 256 bytes),
an absolute `/`-prefixed directory (at most 4096 bytes), and, when present, a
nonempty reference (at most 512 bytes); control characters and unknown origin
fields are rejected. Nod does not check the directory on its host, execute it,
or change into it. Treat origin-write issuers as trusted routing authorities.

Origin is immutable. Matching idempotency retries reuse the original request;
changed origin under the same key conflicts. Origin-absent callers retain the
legacy fingerprint behavior. Pending dedupe is not durable idempotency: a
supplied origin must match the existing binding, including rejecting a supplied
origin when the existing request has none. An origin-absent dedupe retry neither
erases nor replaces an existing binding. Deduped calls add no event/revision.

Protected integration routes (Bearer admin or issuer; devices forbidden):

- `GET /api/v1/integrations/events?after=0&limit=100` returns
  `{events:[{seq,envelope}],next_cursor,high_water}`. `after` defaults to zero;
  `limit` is 1–500. For bounded catch-up retain the first `high_water` and pass
  `through=<high_water>` on subsequent pages with `after=<next_cursor>`.
  Cursors are local journal sequence numbers, not request revisions or broker
  sequences. `through` must be between `after` and the current high-water.
  Cursor advancement includes scanned unauthorized rows: an empty filtered page
  is not the end unless the cursor has reached the fixed high-water.
- `GET /api/v1/integrations/events/{event_id}` returns
  `{envelope,channel_id,created_by_issuer_token_id,origin,decision}`. Read
  authorization uses the saved channel even after request pruning; existing
  issuer request-write scopes imply read. Read-capable issuers can scan but see
  only authorized channels. Revoked credentials do not retain access. Detail
  contains exactly the accepted individual decision, not the first answer from
  a later cumulative snapshot.
- `POST /api/v1/integrations/requests/{request_id}/origin` accepts the origin
  object directly. Requires channel request-write authorization; an issuer must
  also be the request's creator (admin may register). Pending-only: absent
  binding is installed, same binding is idempotent, replacement conflicts.
  This does not increment revision, fabricate an event, or rewrite original
  created-event detail. Reconcile migration races before owner cutover.

One accepted create, individual answer, cancel or expiry produces one immutable
event/revision transactionally. Types are `nod.request.created`,
`nod.answer.recorded`, `nod.request.cancelled`, `nod.request.expired`; NATS
subjects prepend `ev.`. CloudEvents 1.0 fields include stable `id`, persisted
node `source` (`nod/<node-id>`), request-ID `subject`, `type`, `time`, and JSON
`data`: `schema_version`, `request_id`, `revision`, `aggregate_status`, and
`decision_resolution`. Answers also carry opaque `decision_id` equal to event
ID. Per-user intermediate answers remain aggregate `pending`; final/shared
answers are `resolved`. Process each unseen individual event, including older
revisions delivered out of order; do not deduplicate by request ID alone.

Broad events omit answer text/options, signatures, recipients and origin
session/directory/reference. IDs/timing/status still reveal activity. Fetch
private evidence only through authorized Nod HTTP, not an event-supplied URL.
Journal evidence is retained independently of request pruning and broker
retention. Existing signed-device decision semantics are unchanged; neither a
bus message nor callback grants approval. No broker command endpoint or client
broker credentials are introduced.

List visible requests for a registered device:

```bash
curl -sS "http://127.0.0.1:8767/api/v1/requests?limit=500" \
  -H "Authorization: Bearer $NOD_DEVICE_TOKEN"
```

The response is `{ "requests": [...], "next_cursor": "..." }`, with a null
cursor at the end. Optional query fields are `channel_id`, `search`,
`include_cleared`, `limit` (default 100, clamped to 0–500), and `before` (the
previous `next_cursor`). The first page contains all matching pending requests
plus one handled page; subsequent pages contain only handled requests, ordered
by creation time and ID descending. Search matches title, summary, and body.
Use a fresh first page after changing the search/channel filter. Invalid or
oversized cursors return 400; cursor contents are not authorization.

`POST /api/v1/devices/me/channels/{channel_id}/clear` hides handled items for
that user while keeping pending requests visible. `include_cleared=true` makes
hidden history browsable. Requests handled after a clear remain visible.
Retention removes terminal requests after their resolution/status-change window;
pending requests remain until handled or explicitly expired.

Read or wait for decisions:

```bash
curl -sS http://127.0.0.1:8767/api/v1/requests/$REQUEST_ID/decision \
  -H "Authorization: Bearer $NOD_ISSUER_TOKEN"

curl -sS "http://127.0.0.1:8767/api/v1/requests/$REQUEST_ID/wait?timeout_seconds=55" \
  -H "Authorization: Bearer $NOD_ISSUER_TOKEN"
```

Submit a signed decision:

```json
{
  "text": "ship it",
  "signature": {
    "key_id": "device-key-id",
    "algorithm": "p256_mldsa65_v1",
    "nonce": "unique-device-nonce",
    "signed_at": "2026-05-31T12:00:00.000Z",
    "request_digest": "server-provided-request-digest",
    "signature": "base64url-der-ecdsa-signature"
  }
}
```

The signed payload is the UTF-8 string:

```text
nod-decision-v1
request_id:<request id>
request_digest:<request digest>
option_id:<option id>
option_kind:<option kind>
user_id:<user id>
device_id:<device id>
key_id:<key id>
nonce:<nonce>
signed_at:<UTC timestamp with milliseconds>
text_sha256:<sha256 hex of trimmed response text>
```

`p256_mldsa65_v1` is two signatures over that payload, and the server requires
both to verify:

| Value | Bytes (base64url, no padding) |
|---|---|
| `public_key` | `0x01`, P-256 key as an uncompressed SEC1 point (65), ML-DSA-65 key (1952) |
| `signature` | `0x01`, DER length as u16 big-endian, P-256 ECDSA/SHA-256 DER signature, ML-DSA-65 signature (3309) |

The P-256 key signs `nod-composite-p256-mldsa65-v1`, one zero byte, then the
payload. The ML-DSA-65 key signs the payload with `nod-composite-p256-mldsa65-v1`
as its FIPS 204 context. A device enrolled under any other algorithm is revoked
when the server starts and must enroll again.

The server verifies both signatures, rejects nonce reuse per
device key, and stores the signature metadata on the decision record. A
signature is mandatory: an unsigned submission, or one from a device row
without a registered key, is rejected with 400, so a recorded decision from a
device always carries a `signature` record. `signature: null` on a decision view
is therefore a verification failure, not a weaker form of approval.

### Verifying a decision

Reading `/decision` or `/wait` tells you what the server recorded. To know a
pinned device actually signed it, verify the receipt yourself with
`nod-verify` (shipped next to `nod-server`) or `nod_proto::verify_decision_receipt`:

```bash
nod-verify --request created.json --decision decision.json --keys keys.json \
  --expect-user owner --expect-option approve
```

- `created.json` is the `POST /api/v1/requests` response body (or its
  `request` object). `signature.request_digest` must equal the digest
  recomputed from it under one of the encoders valid for that card: for an
  ordinary card the structured `nod-request-v1` over
  `signing.recipients_commitment` (or the legacy line snapshot / legacy
  `nod-request-v2`), for a card with an `answer_field` the value
  `nod-request-v2` (or the legacy `nod-request-v3`); never the line snapshot
  for a value card. The report names the encoder that matched
  (`digest_encoder`: `structured`, `value`, or `legacy-*`) and its tag
  (`digest_version`); see [the signing note](../../../docs/signing.md).
- `decision.json` is the `/decision` or `/wait` body, the callback body, or a
  bare decision record. For `per_user` responses `--expect-user` picks the entry.
- `keys.json` is `{"keys":[{"user_id":"owner","key_id":"…","public_key":"…"}]}`
  with values copied from the admin devices list (`signing_key_id`,
  `signing_public_key`) at enrollment time. The `public_key` the server embeds
  in a receipt is ignored.

The verifier refuses `signature: null`, requires `algorithm` to be
`p256_mldsa65_v1`, rebuilds `signing_payload` from the decision's fields
(`nod-decision-v1`, or `nod-decision-v2` with `answer_value`) and requires byte
equality with the recorded payload, checks the option id and kind against the
created request's options (or the implicit `dismiss` of an optionless request),
and verifies the signature under the pinned key. Exit `0` is a full pass, `1` a
verification failure, `2` an input error; stdout is one JSON line naming the
verified user, device, key and option. Act only on exit 0.


Text-capable options (`requires_text` and `*_with_text` kinds) display a text
input; text remains optional in the existing protocol. Clients should label it
optional. An implicit `dismiss` is valid only when the request has no options.

## Per-device alert controls

`PUT /api/v1/devices/me/notification-preferences` replaces the current device's
preferences and returns `{ "ok": true }`:

```json
{
  "hide_content": true,
  "muted_channels": ["builds"],
  "snoozed_until": "2026-09-23T12:00:00Z"
}
```

Defaults are `false`, `[]`, and `null`. The settings appear on
`UserDevice.notification_preferences`, including `/api/v1/users/me`'s
`current_device`. Channel IDs must be valid slugs, at most 100 entries; duplicates
are normalized. An active snooze or a muted channel suppresses this device's
alerts while requests remain in its inbox. Hidden content replaces all native
preview text with safe defaults. Preference updates emit `device_preferences_updated`
for clients to refresh; push token changes emit `device_push_updated`. Both are
scoped to the owning user. Use OS Focus/Do Not Disturb for recurring quiet hours.

## Operations and receipt evidence

`GET /api/v1/admin/activity` returns the latest 50 full requests, latest 100 push
delivery records, and `{ "healthy": bool, "last_error": string|null }` audit
health. Each delivery includes `request_id`, `device_id`, `status`, `attempts`,
`updated_at`, and `error`; statuses are `queued`, `sending`, `accepted`, `failed`,
and `skipped`. Accepted means the upstream accepted the push, not that a person
saw it. See [delivery policies and backup/restore](../../../docs/deploy.md#callback-audit-and-delivery-policies).

Activity also returns `integrations` with `publisher_status`,
`lifecycle_total`, `lifecycle_pending`, `lifecycle_retrying`,
`lifecycle_max_attempts`, `lifecycle_oldest_pending_at`, `callbacks_queued`,
`callbacks_retrying`, `callbacks_blocked_policy`, `callbacks_sending`,
`callbacks_delivered`, `callbacks_max_attempts`, and
`callbacks_oldest_pending_at`. Oldest timestamps are nullable. Connected is
connection readiness, not proof all events were published; JSONL audit health
is separate from lifecycle/callback/push delivery readiness. Queue summaries
are operational state, not full per-attempt audit history.

New signature receipts include `public_key` alongside the canonical
`signing_payload` and signature. Device revocation and user deletion preserve
historical device keys, recipients, and receipts; revoked credentials cannot
open or retain an authorized WebSocket. Deleted user IDs remain reserved.
Installed legacy records may omit `public_key`; retained device records are the
historical verifier. Audit archives are independently retained when terminal
requests leave SQLite retention.
