# Request and decision signing

## The card

The server writes each card once, as one JSON string, and stores it. It comes with the card as `card`. A device shows what
that string says, and signs its digest: `sha256("nod-card-v1\n" + card)`, in hex. Nobody re-encodes a card, so a client needs
no canonical encoder.

A signature covers the string, not the readable fields next to it. `nod-verify` therefore also checks that they say the
same, and reports the encoder as `card`.

## The answer

An approval or a refusal must be signed: `approve`, `reject` and their `_with_text` forms. So either can be proven later,
together with its note. The Apple apps' keys work only after Face ID, Touch ID or the device's password. Other answers may
come without a signature.

A device signs these lines, each ending in a newline:

```
nod-decision-v1
request_id:<the card's id>
request_digest:<the digest above>
option_id:<the chosen option>
option_kind:<its kind>
user_id:<the person>
device_id:<the device>
key_id:<the key pair>
nonce:<a fresh random value>
signed_at:<UTC time with milliseconds, ending in Z>
text_sha256:<sha256 of the trimmed reply, or of nothing>
```

## The signature: `p256_mldsa65_v1`

Two keys sign, P-256 and the post-quantum ML-DSA-65 (FIPS 204), and both signatures must verify. A forger has to break both.

| | Bytes, base64url without padding |
| --- | --- |
| Public key | `0x01`, the P-256 key (65, uncompressed), the ML-DSA-65 key (1952) |
| Signature | `0x01`, the P-256 signature's length (2), that signature (DER), the ML-DSA-65 signature (3309) |

Both halves are tied to this scheme by the label `nod-composite-p256-mldsa65-v1`. P-256 signs the label, a zero byte and the
lines above. ML-DSA-65 signs the lines with the label as its context string. So a signature made for Nod is worth nothing
elsewhere, and the reverse.

A new scheme gets a new algorithm name and a new first byte. It is a change to [`signing.rs`](../nod-proto/src/signing.rs) and
the app's `Device.swift`. Devices then pair again, and verifiers get the new keys. When the server starts, it revokes devices
whose key uses another scheme.

## Older digests

Before `card`, clients rebuilt the digest from the card's fields. The server and `nod-verify` still accept every such digest, so
old answers keep verifying as long as the signature itself uses the current scheme. None is used for new signatures.

| Tag | What it covers | Name in the `nod-verify` report |
| --- | --- | --- |
| `nod-request-v1` | the fields and a salted commitment to the recipients | `structured` |
| `nod-request-v1` | the fields in the first layout, with the recipients readable | `legacy-line-snapshot` |
| `nod-request-v2` | same as `structured`, under its first tag | `legacy-structured` |
| `nod-request-v2` | a card with an `answer_field`; pairs with `nod-decision-v2` | `value` |
| `nod-request-v3` | same as `value`, under its first tag | `legacy-value` |

A card with an `answer_field` is only matched against the two value digests, any other card only against the rest. The code and
its frozen test values are in [`signing.rs`](../nod-proto/src/signing.rs) and
[`value_signing.rs`](../nod-proto/src/value_signing.rs).
