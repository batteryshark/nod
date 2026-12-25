---
name: nod-notification-author
description: Design high-quality Nod request payloads for automations, agents, scripts, and services, including audience targeting, decision behavior, options, dedupe, expiry, and privacy-safe notification text.
---

# Nod Notification Author

Use this skill when an agent needs to create, review, or improve a Nod request
payload for a human-facing automation.

## Principle

The reader's attention is finite. A card can be judged at a glance, and its details are a tap away. Red appears only when a
check found something that doesn't add up, so never use it for a card that is merely risky.

## Workflow

1. Identify the human decision needed, the issuer service, and the risk of
   getting no answer or the wrong answer.
2. Choose the audience:
   - Whole channel: use the token for that channel and omit `recipients`.
   - Specific users: set `recipients` to user ids on that channel.
3. Choose the decision mode:
   - `shared`: first valid response resolves the request for everyone.
   - `per_user`: each recipient records a decision; the request resolves after
     all recipients respond.
   - Quorum: Nod v1 has no server-side quorum field. Use `per_user`, then have
     the issuer read or wait for decisions and decide when enough responses have
     arrived.
4. Write copy for a small card, not a log dump:
   - `title`: the decision in one sentence.
   - `summary`: the shortest useful scan line.
   - `body_markdown`: the why, consequence, deadline, and next step.
   - `fields`: short facts that should be easy to compare.
   - `links`: runbooks, diffs, dashboards, receipts, or source records.
5. Choose options that map to real outcomes. Use `approve_with_text` or
   `reject_with_text` when a comment matters.
6. Add delivery behavior:
   - `dedupe_key` for retry-safe automations.
   - `expires_at` for stale decisions.
   - issuer-side wait/read when the automation needs the result.
7. Protect privacy. Put sensitive details in the request body, fields, or links;
   use `notification.redact` for push-safe lock-screen text.
8. Validate against the request contract before sending.
9. Keep the create response. Before acting on any outcome, pipe that create
   response and the decision (from read or wait) through
   `nod-verify` with your pinned device keys, and act only on exit 0. The
   server's `verified: true` is not your evidence; the verifier's exit code is.

## Final Authority

The server is not the root of trust for "approved". `nod-verify` recomputes the
request digest from the create response you hold, rebuilds the canonical signing
payload from the decision, and checks the device signature against keys you
pinned out of band from the admin devices list. An approval with
no signature, an unknown key, a mismatched digest, or any non-zero exit
is not an approval, whatever the response body says.

## References

- Read `references/request-contract.md` before generating new payload shapes or
  reviewing field names.
- Read `references/payload-examples.md` for copyable JSON patterns.
- Read `references/validation-and-privacy.md` before testing a sender, handling
  secrets, APNs, local client smoke checks, or verifying a
  decision with `nod-verify`.

## Output Standard

When authoring a request, produce:

- The final JSON payload.
- A short note naming the audience and decision mode.
- Any issuer-side follow-up needed, especially for quorum.
- The `nod-verify` invocation the issuer runs before acting, with the expected
  user and option.
- A privacy note if push notifications may be shown on a lock screen.
