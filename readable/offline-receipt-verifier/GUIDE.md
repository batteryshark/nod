# Use the Nod offline receipt verifier

Owner: **Factory durable-code**. Candidate local branch:
`durable/offline-receipt-verifier`, based on
`db32f389ebedae973d85e17dbe15e72d9a7b4310`. No published release or pushed
revision is claimed. License: AGPL-3.0-only; check suitability before adoption.

## Dependency and call

In another Rust project's `Cargo.toml`, use the existing crate directly:

```toml
[dependencies]
nod-proto = { path = "/home/factory/work/durable-code/nod-promotion/project/nod-proto" }
chrono = "0.4"
```

Import `nod_proto::{verify_decision_receipt, ReceiptVerificationInput, PinnedKey}`.
With a saved `Request`, a returned `Decision`, your `Vec<PinnedKey>` and clock:

```rust
let verified = verify_decision_receipt(ReceiptVerificationInput {
    request: &saved_request,
    decision: &returned_decision,
    pinned_keys: &trusted_pins,
    now,
    max_clock_skew: None, // ten minutes
    strict_time: true,
})?;
```

The complete file-reading consumer is
`nod-proto/examples/verify_receipt.rs`. It accepts a create-response envelope,
a bare decision, caller-owned pins JSON and an RFC3339 clock. It uses only
the actual library, not the CLI or another verifier implementation.
To copy that file into another project's `src/main.rs`, also add
`serde = { version = "1", features = ["derive"] }` and `serde_json = "1"`
for its file parsing. Run it with absolute fixture paths.

From this Nod checkout, with Rust/Cargo available and dependencies cached:

```sh
F=tools/nod-verify/tests/fixtures/offline
cargo run --locked --offline -p nod-proto --example verify_receipt -- \
  "$F/created.json" "$F/decision.json" "$F/keys.json" 2026-12-02T10:01:00Z
```

Expected: `42: alice/phone signed approve`. Substitute `other-keys.json`:
refusal, exit 1. These are public synthetic fixtures, not deployable trust pins.
Cargo offline mode requires a populated dependency cache; execution needs no network.

## Caller responsibilities and results

Save the create response and confirm its content is what you intended to ask.
Supply pins recorded through your trusted enrollment path, never keys obtained
from the receipt itself. Each pin has `user_id`, `key_id`, base64url-no-padding
uncompressed SEC1 P-256 `public_key`, and optional `device_id`. The first
user/key-id match wins; avoid duplicates. Maintain revocation/enrollment state.
Supply a trustworthy clock and choose tolerance and strictness explicitly.

The function returns `Result<VerifiedReceipt, ReceiptError>`. On `Err`, do not
act: report the typed error (or its Display text). On `Ok`, inspect warnings,
then enforce your expected user/device/choice and application authorization.
The result includes the matched digest encoder; a legacy encoder is compatible,
not evidence of a current device. Passing does not prevent replay, check current
enrollment, enforce request expiry, or prove a person's intent. Track used
receipts/nonces and your action state yourself.

For file-oriented use, `nod-verify` also accepts decision envelopes and
`--expect-user`/`--expect-option`. Its one-line JSON and exit codes are:
0 pass (possibly warnings), 1 verification/expectation failure, 2 input error.
The library example above is not that CLI and uses exit 1 for all failures.

## Fixed check and revision policy

```sh
cargo test --locked --offline -p nod-verify --test cli \
  fixed_offline_receipt_contract -- --exact
```

Broader compatibility: `cargo test --locked --offline -p nod-proto -p nod-verify`.
The fixed check uses saved synthetic signatures, public pins and a fixed clock;
it exercises valid, wrong pin, attached-key non-authority, altered request,
choice/payload/nonce, time normalization, strict/lenient time and error ordering.

After principal approval and chief's push, replace the local path dependency
with `nod-proto = { git = "https://github.com/batteryshark/nod", rev = "<chief-approved-pushed-commit>" }`.
The placeholder is not usable until that commit exists remotely. No push is
part of this candidate.
