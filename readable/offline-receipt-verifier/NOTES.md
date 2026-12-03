# Offline receipt verifier: source and observation record

Owner: Factory durable-code. Base: db32f389ebedae973d85e17dbe15e72d9a7b4310,
local origin/main of batteryshark/nod. Work branch:
durable/offline-receipt-verifier. No push or release.

## Piece and reading problem

Action: establish what a caller-trusted device key signed, using the saved
request, receipt and clock without a server.

Before, timestamp normalization and the ordinary/value payload switch were
interleaved into the main verifier between pin selection and signature
checking. `rebuild_receipt_payload` now names that operation; its caller
visibly compares bytes and verifies them with the pinned key. Timestamp parsing
still precedes payload-version checks, equality still precedes signature
verification, clock policy still follows it. The helper returns the same parsed
timestamp used by both payload construction and clock checks.

Only that private extraction and the previously inaccurate check-order doc
comment changed in production code. Public types/API, error strings, wire
encoders, digest candidate order, first-match pin lookup, option resolution,
time policy and CLI are unchanged. The original whole file is retained in
`before/receipt.rs`. No new dependency, crate or framework was added.

## Connected fixed input

The four JSON files under `tools/nod-verify/tests/fixtures/offline` are exact
copies of the retained public synthetic example from
`nod-kit/project/readable/checking-the-answer/run/example` in the durable-code
workspace. They contain the create response, signed bare decision, trusted
public pins and alternate public pins. No private keys are retained.

These frozen signatures and keys make the check deterministic without signing
again: #42, “Promote build 17.”, alice/phone, Approve, example-nonce, signed
2026-12-02T10:01:00.000Z. Clock: 10:01 for ordinary checks and 10:12 for skew.
The current structured request digest is
0ae7b94c648cfff1aca019fba36ee8dcad393e56558156c3800e3d720a7cc771.

`fixed_offline_receipt_contract` in the existing CLI test file checks the full
successful report, wrong pin refusal, ignored attached key and verified flag,
altered body, choice, recorded payload and nonce, equivalent timestamp
normalization, strict/lenient time, and two error-precedence combinations.
Existing tests continue to cover all five digest encoders, value cards,
implicit dismissal, request/decision envelopes, per-user views, input errors,
unsigned receipts and other tampering. Those older tests generate synthetic
keys; only the new fixed test is independent of RNG.

## Source claim pointers

- Entry and public contract: `nod-proto/src/receipt.rs`,
  `ReceiptVerificationInput`, `PinnedKey`, `VerifiedReceipt`, `ReceiptError`,
  `verify_decision_receipt`; re-exported by `nod-proto/src/lib.rs`.
- Pin authority, ordering and clock warnings: `verify_decision_receipt`.
  `signature.public_key` and `signature.verified` are never consulted.
- Signed timestamp and payload versions: `rebuild_receipt_payload`;
  `nod-proto/src/signing.rs::decision_signing_payload`;
  `nod-proto/src/value_signing.rs::decision_signing_payload_v2`.
- Card content and recipient commitment: `signing.rs::structured_request_digest`,
  `recipients_commitment`; value content in
  `value_signing.rs::value_request_digest_with_version`.
- Legacy compatibility and encoder identity: `receipt.rs::match_request_digest`;
  option membership and implicit dismiss: `resolve_option`.
- P-256 and DER verification: `signing.rs::verify_payload`, `decode_public_key`.
- Actual production caller: `tools/nod-verify/src/main.rs::run` passes loaded
  request, selected decision, caller pins and clock into the library, then
  checks expected user/option. `load_keys` validates key input; `load_request`
  and `load_decision` accept the documented envelopes. Main emits one JSON
  line, exit 0/1/2.
- Small runnable library consumer: `nod-proto/examples/verify_receipt.rs`.
  No network or server dependency is called.
- Device-side signing path traced (not executed):
  `client/nod-client-core/src/signing.rs::build_value_decision_signature`.
  It validates field/answer, recomputes the request digest, checks the digest
  of the rendered card, then calls the same ordinary/value payload encoders
  and the device signer. The offline verifier does not repeat all device-side
  answer-field validation; its result is signed facts, not application policy.

## Checks run

The lead restored the previously used isolated distro SDK. Environment:

    S=/home/factory/.local/share/factory/runtime/tmp/opencode/durable-code-rust
    export PATH="$S/sdk/usr/bin:$PATH"
    export LD_LIBRARY_PATH="$S/sdk/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    export CARGO_HOME="$S/cargo" CARGO_TARGET_DIR="$S/target" TMPDIR="$S"

Before production cleanup, first fixed test command (locked, public dependency
downloads permitted) passed:

    cargo test --locked -p nod-verify --test cli fixed_offline_receipt_contract -- --exact

Then the SAME locked/offline command ran before and after the extraction:

    cargo test --locked --offline -p nod-proto -p nod-verify

Both passed: 38 protocol unit tests (including 15 receipt tests), 1 CLI unit
test and 7 CLI integration tests, including the new fixed test. Zero doctests.
Logs retained by the lead under `batches/v129/{fixed-before,before,after}.txt`.

The guide's `cargo run --locked --offline -p nod-proto --example verify_receipt`
command ran with the fixture inputs and fixed clock. Correct pin: exit 0,
`42: alice/phone signed approve`. Alternate pin: exit 1,
`receipt refused: signature does not verify under the pinned key: signature verification failed`.
Log: `batches/v129/consumer.txt`.

## Looks wrong / limits kept

No newly demonstrated security defect was silently fixed. Existing boundary
limits are made explicit: first matching pin wins; enrollment/revocation and
nonce reuse are not looked up; expiry is signed content but not enforced
against a clock here; server resolution time is unsigned and warning-only;
the returned decision's copied option_label and delivery state are not signed
decision authority. Original request option labels are bound by its digest.
Caller application authorization is separate from signature validity.

These runs establish only the exercised synthetic behavior on this Linux SDK,
not universal equivalence, production key safety, Apple client behavior, live
enrollment/revocation, or a cryptographic audit. No mutation test or independent
review was run. Lead owns one trust-boundary review, a separate-project
consumer check, publication and served 390x844 inspection with actual CSP.

## Storage and page

297 GB available before building; existing restored Cargo cache reused.
One target tree: `$S/target`, retained for lead acceptance, not deleted here.
SDK/cache/target are disposable after lead acceptance; source, fixtures,
before file, pages, diagrams and logs are retained evidence.

Canonical renderer:

    /home/factory/work/durable-code/kit/readable-code/bin/read-page readable/offline-receipt-verifier/READ.page
    /home/factory/work/durable-code/kit/readable-code/bin/read-page readable/offline-receipt-verifier/GUIDE.page

Five static SVGs are embedded inline into READ.html. Relative guide links
assume the whole folder is served at `/kit/nod-verifier/`; the map link is
the existing absolute `/kit/nod-map/MAP.html`. Local generation is not a
served phone/CSP observation.
