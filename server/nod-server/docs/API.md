# Nod API

Protected JSON endpoints use `Authorization: Bearer <token>`. Admin endpoints
also accept the signed `nod_admin_session` cookie set by `/admin/session`.

Token types:

- Admin token: configured by `NOD_ADMIN_TOKEN`.
- Issuer token: created by the admin API for one channel. A sender uses it to
  create requests, read decisions in its channel, and cancel its own pending
  requests. The token decides the channel: a `channel_id` in the request is
  ignored. A script that sends to two channels needs two tokens.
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
  -d '{"name":"agents","channel_id":"default"}'
```

`PUT /api/v1/admin/issuer-tokens/{id}` with `{"channel_id":"…"}` moves the sender
without changing its token. `POST …/{id}/replace` returns a new token and ends the
old one, `DELETE …/{id}` removes the sender, and `POST …/{id}/restore` undoes that.
`DELETE /api/v1/admin/channels/{id}` also removes the channel's senders unless
`?move_senders_to=` names another channel.

A token made before v2.0.0 that could send to only one channel now belongs to it.
Any other keeps its old scopes until it is moved to a channel.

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
  }
}
```

`signing_key` is required: enrollment without one returns 400 and leaves the
code unused. Every approval and refusal must carry a signature verified under the key
registered at enrollment, and a device row that lacks a key cannot decide. The enrollment response and `/api/v1/users/me/devices`
return `signing_key_id` and `signing_public_key` for each device, and so does the
admin device list — public material, meant to be pinned by agents (see
[Verifying a decision](#verifying-a-decision)).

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
has registered a token for the app the server pushes to. `websocket` means clients should present `created` WebSocket sync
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
      {"id":"canary","label":"Canary only","kind":"custom","style":"recommended","description":"One server, for an hour."},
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

An approve option's label starts with "Approve", a reject option's with "Reject", and no other label uses those words.
Any other label is refused with 400. Use `custom` for a choice that permits nothing, such as "In an hour".

`description` puts a line under an option, and `"style": "recommended"` marks the one you would pick.

A field with `"style": "mismatch"` turns the card red in the apps and puts its value on top as the sender's warning. Use it only
when your own check found that something on the card isn't true, such as `{"label":"Script","value":"The agent says it only
lists files, but line 12 deletes a folder.","style":"mismatch"}`. Older apps show it as an ordinary field. The apps also look for
misleading links, addresses and text themselves.

`request.card` is the whole card as one JSON string, written once by the server. A device signs
`sha256("nod-card-v1\n" + card)`, in hex, and should show what that string says rather than the fields beside it.
`signing.recipients_commitment` stands for the recipient list without revealing it to other recipients. The other digests
in a response are for clients from before `card`. See [the signing note](../../../docs/signing.md).

A create that sets `answer_field` or `callback_url` is refused with 400.

`recipients` explicitly targets users even when they have unsubscribed from the
channel. When omitted, Nod targets the current subscribers. `decision_resolution`
can be `shared` (one decision resolves the request) or `per_user` (each recipient
resolves their own copy). Device views hide other recipients and per-user
receipts.

Only an admin puts someone in a channel or takes them out, with
`PUT /api/v1/admin/users/{id}/subscriptions`. Someone new starts in none. A device
can turn a channel its person is in off and on again, and sees no other channel;
the owner's devices see and may join them all. Leaving a channel also ends access
to its cards, except those that name the person in `recipients`.

Use an optional `idempotency_key` for retries after an uncertain HTTP response.
It is 1–128 bytes, scoped to the issuer and channel, and returns the same request
even after resolution or cancellation. Reusing it with changed parsed content
returns 409. Its record survives until the request is removed by retention or
channel deletion. `dedupe_key` retains its separate pending-only behavior.
Both fields are accepted by `/api/v1/admin/test-requests`.

Nod does not call back: read `/decision` or hold `/wait` open, then run the
decision through [`nod-verify`](#verifying-a-decision) with your pinned keys
before acting.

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
    "request_digest": "sha256-of-the-card-text",
    "signature": "base64url-composite-signature"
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
device key, and stores the signature metadata on the decision record. An
approval or a refusal (`approve`, `reject` and their `_with_text` forms) without a signature is rejected with
400, so a recorded one always carries a `signature` record, and one without
it is a verification failure. Other answers may be sent without a signature.

### Verifying a decision

Reading `/decision` or `/wait` tells you what the server recorded. To know a
pinned device actually signed it, verify the receipt yourself with
`nod-verify` (shipped next to `nod-server`) or `nod_proto::verify_decision_receipt`:

```bash
nod-verify --request created.json --decision decision.json --keys keys.json \
  --expect-user owner --expect-option approve
```

- `created.json` is the `POST /api/v1/requests` response body (or its `request` object). The signature must cover its
  `card` text, and its readable fields must say the same as that text. The report's `digest_encoder` is then `card`; other
  values name a digest from an older client, described in [the signing note](../../../docs/signing.md).
- `decision.json` is the `/decision` or `/wait` body, or a
  bare decision record. For `per_user` responses `--expect-user` picks the entry.
- `keys.json` is `{"keys":[{"user_id":"owner","key_id":"…","public_key":"…"}]}`
  with values copied from the admin devices list (`signing_key_id`,
  `signing_public_key`) at enrollment time. The `public_key` the server embeds
  in a receipt is ignored.

The verifier refuses an answer without a signature, requires `algorithm` to be
`p256_mldsa65_v1`, rebuilds `signing_payload` from the decision's fields
(`nod-decision-v1`, or `nod-decision-v2` with `answer_value`) and requires byte
equality with the recorded payload, checks the option id and kind against the
created request's options (or the implicit `dismiss` of an optionless request),
and verifies the signature under the pinned key. Exit `0` is a full pass, `1` a
verification failure, `2` an input error; stdout is one JSON line naming the
verified user, device, key and option. Act only on exit 0.


Text-capable options (`requires_text` and `*_with_text` kinds) display a text
input; text remains optional in the existing protocol. Clients should label it
optional. A plain `approve` or `reject` may carry text too, and the signature
covers it. An implicit `dismiss` is valid only when the request has no options.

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

`GET /api/v1/admin/overview` returns the setup: channels, senders, devices,
removed ones, recent refusals, passkeys, and audit health. Devices whose alerts
fail carry `no_alerts` with the time, the count and the last error.

`GET /api/v1/admin/cards` lists cards newest first, 60 at a time, with `next` as
the following `before`. It takes `q`, `channel`, `sender`, `device`, `id`, and
`show` (`all`, `waiting`, `missed`). Each card has its title, answer, and one
`alerts` entry per phone: `queued`, `sending`, `accepted`, `failed` or `skipped`,
with the reason. Accepted means Apple took the push, not that a person saw it.
Card bodies are never included.

Cards the server refused appear here with `status: "refused"`, a `reason` and how
many times the same card was refused. They are not requests: no device receives
them and they cannot be answered. They are pruned with everything else. See
[delivery policies and backup/restore](../../../docs/deploy.md#audit-and-delivery-policies).

### Touch ID

`POST /admin/challenge` with a `purpose` (`sign_in`, `add_device`,
`change_passkeys`, `register`) returns a single-use challenge and the registered
passkey IDs. `POST /admin/session/passkey` trades an assertion for a session.
While a passkey exists, a session must add `confirm` to
`POST /api/v1/admin/users/{id}/enrollment-codes`: either
`{"passkey": <assertion>}` for that purpose or `{"token": "<admin token>"}`.
Otherwise the answer is 403 `confirmation_required`. Registering or removing a
passkey always needs one. Requests that send the admin token as a bearer token are
unaffected. Only ES256 with user verification is accepted.

New signature receipts include `public_key` alongside the canonical
`signing_payload` and signature. Device revocation and user deletion preserve
historical device keys, recipients, and receipts; revoked credentials cannot
open or retain an authorized WebSocket. Deleted user IDs remain reserved.
Installed legacy records may omit `public_key`; retained device records are the
historical verifier. Audit archives are independently retained when terminal
requests leave SQLite retention.
