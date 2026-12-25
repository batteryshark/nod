# Nod Request Contract

Nod request creation is strict. `POST /api/v1/requests` rejects unknown top-level
fields, so use the names below exactly.

## Create Request Fields

Required:

- `title`: non-empty, trimmed, maximum 200 characters.

Common optional fields:

- `channel_id`: ignored for a normal issuer token, which belongs to one channel.
- `recipients`: non-empty list of user ids when targeting specific users.
- `decision_resolution`: `shared` or `per_user`, defaults to `shared`.
- `summary`: short scan line. If empty, Nod derives it from the first body line.
- `body_markdown`: detailed body shown inside Nod clients.
- `fields`: list of `{ "label": "...", "value": "...", "style": "..." }`.
  `"style": "mismatch"` turns the card red and shows `value`, one short sentence, at the
  top as the sender's warning. Use it only when your code compared a claim with the
  facts and they differ: "The agent says 3 files changed, but the pull request has 11."
  Don't use it for risk, doubt or a reminder to be careful. Other styles do nothing.
- `links`: list of `{ "label": "...", "url": "https://..." }`. To open a
  conversation in the OpenChamber app instead of a browser, use
  `openchamber://session/<session id>`. No other scheme or OpenChamber link is
  accepted. Links inside `body_markdown` stay http or https only.
- `image_url`: optional image URL for clients that display one.
- `notification`: APNs alert presentation controls.
- `dedupe_key`: retry id for a pending request in the same channel.
- `expires_at`: RFC 3339 UTC timestamp.
- `options`: list of request options.
- `template_id`, `template_version`, `variables`: accepted metadata for rendered
  templates. Nod stores the rendered request snapshot, not the template inputs.

Do not use `source_id`; use `channel_id`.

The app checks every card itself and turns it red, whatever the sender says, when a
link's words are one address and it opens another, an address has look-alike letters
or a `name@` posing as the site, hidden characters reverse the text or carry a message,
the alert names an address the card doesn't, or an approve or reject choice is described
as its opposite. Give a link words that describe it, or its exact address.

## Audience

Whole-channel fanout:

- Set `channel_id`.
- Omit `recipients`.
- Nod sends to every subscribed user on that channel.

Specific-user targeting:

- Set `channel_id`.
- Set `recipients` to user ids.
- Only those users can see or answer the request.
- Duplicate recipients are collapsed.
- An empty `recipients` array is invalid.

## Decision Resolution

`shared`:

- Default behavior.
- First valid device response resolves the request.
- All recipients see the same final decision.
- Good for "any authorized person can approve" workflows.

`per_user`:

- Every targeted recipient has an independent decision.
- The aggregate request stays pending until all recipients decide.
- The decision read API includes `decisions` and `pending_recipients`.
- Good for acknowledgments, roll calls, and multi-person confirmations.

Quorum:

- Nod v1 has no `quorum`, `required_count`, voting, or threshold field.
- Implement quorum in the issuer:
  1. Send a `per_user` request.
  2. Poll or wait on `/api/v1/requests/{request_id}/decision`.
  3. Run each entry in `decisions` through `nod-verify --expect-user <user>`
     with your pinned keys; count only entries that exit 0.
  4. Act when the external quorum rule is satisfied.
  5. Optionally ignore late responses or cancel pending work in the issuer.

## Options

Option fields:

- `id`: ASCII slug, unique within the request.
- `label`: human-facing button label, required. An `approve` label starts with
  "Approve", a `reject` label with "Reject", and no other label uses those words.
  Anything else is refused with 400.
- `description`: optional line under the label. Use it when a choice needs explaining,
  instead of describing the choices in the body.
- `kind`: one of `approve`, `approve_with_text`, `reject`,
  `reject_with_text`, `dismiss`, `open`, `custom`.
- `style`: `recommended` marks the choice you would pick. Mark at most one.
- `requires_text`: optional boolean. Nod forces this to `true` for
  `approve_with_text` and `reject_with_text`. A person can always add a note to a
  plain `approve` or `reject`, so you don't need either to get one.
- `text_placeholder`: optional prompt shown by clients for text options.
- `destructive`: optional client hint for dangerous actions.
- `foreground`: optional client hint for options that should open the app.

If a request has no options, clients can still submit the implicit `dismiss`
option. Use optionless requests only for informational cards.

## Notification

`notification` only controls APNs alert text:

```json
{
  "redact": true,
  "title": "Nod",
  "body": "Open Nod to review this request."
}
```

If `redact` is false or omitted, APNs uses the request title and summary unless
custom notification title/body are provided. If `redact` is true and title/body
are omitted, Nod uses generic safe defaults.

Requests do not set notification sound. Sound comes from device/server
notification preferences. APNs delivery is best effort; WebSocket sync and
decision reads are the source of truth for state, and `nod-verify` against
pinned device keys is the final authority on whether a decision counts.

## Decision Response

Nod does not call back, and refuses a card that sets `callback_url`. Read
`/api/v1/requests/{request_id}/decision` or hold `/wait` open, then verify the
decision with `nod-verify` against your pinned keys before acting (see
`validation-and-privacy.md`, "Verify Before Acting"). The response contains:

```json
{
  "request_id": "req_123",
  "channel_id": "deploys",
  "status": "resolved",
  "decision": {
    "request_id": "req_123",
    "option_id": "approve",
    "option_kind": "approve",
    "option_label": "Approve",
    "text": "ship it",
    "actor_user_id": "owner",
    "actor_device_id": "device_123",
    "signature": {
      "key_id": "device-key-id",
      "algorithm": "p256_mldsa65_v1",
      "nonce": "unique-device-nonce",
      "signed_at": "2026-06-10T16:29:59.000Z",
      "request_digest": "<64 hex chars: digest of the created request>",
      "signing_payload": "nod-decision-v1\nrequest_id:req_123\n…",
      "signature": "<base64url P-256 + ML-DSA-65 signature>",
      "verified": true,
      "public_key": "<base64url device public key the server attached>"
    },
    "resolved_at": "2026-06-10T16:30:00.000Z"
  },
  "decisions": [],
  "decision_resolution": "shared"
}
```

An approval or a refusal (`approve`, `reject` and their `_with_text` forms) always
carries a `signature` record; other answers may come without one. An approval without a signature is not an
approval: `nod-verify` exits 1 on it, and so should you. Do not trust `verified` or `public_key` from the
server either; the verifier recomputes everything from your create response and
your pinned keys.
