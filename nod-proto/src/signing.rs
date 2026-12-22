//! Canonical request digest, decision signing payload, and the signing crypto —
//! the byte-exact contract that clients sign and the server verifies.
//!
//! A decision is signed twice, by a P-256 key and by an ML-DSA-65 key, and both
//! signatures must verify (`p256_mldsa65_v1`). Forging one needs a break of
//! both: the classical curve and the post-quantum lattice scheme. Apple devices
//! sign with keys in the Secure Enclave; this module verifies. Signing in
//! software is here for tests and tools.
//!
//! Every formatting choice in the canonical strings is load-bearing: millisecond
//! RFC3339 with a `Z` suffix, field order, the `\n` joins, the version tags, and
//! the serde-JSON encoding of `fields`/`links`/`options`. Changing any of it
//! changes existing signatures and invalidates the append-only audit log — so
//! changes must be caught by the protocol-freeze vectors (see the tests below).

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use ml_dsa::MlDsa65;
use p256::ecdsa::{
    signature::{Signer, Verifier},
    Signature, SigningKey, VerifyingKey,
};
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};

use crate::request::{OptionKind, Request};

/// Version tag of the current ordinary (non-value) request digest. This is the
/// structured encoder, and it pairs with [`DECISION_PAYLOAD_VERSION`]: these two
/// are the only ordinary scheme the server issues.
pub const REQUEST_DIGEST_VERSION: &str = "nod-request-v1";
/// Deprecated alias for [`REQUEST_DIGEST_VERSION`]. The constant used to name
/// the structured encoder under its old `nod-request-v2` tag; it now names the
/// same encoder under the collapsed `nod-request-v1` tag.
#[deprecated(
    note = "the structured ordinary encoder is nod-request-v1; use REQUEST_DIGEST_VERSION"
)]
pub const PRIVATE_REQUEST_DIGEST_VERSION: &str = REQUEST_DIGEST_VERSION;
/// Frozen tag of the historical line-snapshot encoder. It shares the string
/// with [`REQUEST_DIGEST_VERSION`] (it was the original v1) but not its bytes;
/// it exists only to verify signatures already recorded.
pub const LEGACY_LINE_SNAPSHOT_REQUEST_DIGEST_VERSION: &str = "nod-request-v1";
/// Frozen tag the structured ordinary encoder carried before the two-digest
/// collapse (`nod-request-v2`). Kept only so already-issued decisions verify.
pub const LEGACY_STRUCTURED_REQUEST_DIGEST_VERSION: &str = "nod-request-v2";
/// Version tag prefixing the decision signing payload.
pub const DECISION_PAYLOAD_VERSION: &str = "nod-decision-v1";

/// Leading byte of every composite key and signature. A different layout or
/// algorithm pair gets a new value and a new algorithm name.
pub const COMPOSITE_VERSION: u8 = 1;
/// Domain separation for both halves: the ML-DSA context string, and a prefix
/// (followed by one zero byte) on what the P-256 key signs. A signature made
/// for this scheme cannot be replayed as a bare signature of either kind.
pub const COMPOSITE_LABEL: &[u8] = b"nod-composite-p256-mldsa65-v1";
/// Uncompressed SEC1 P-256 public key (`0x04 || X || Y`).
pub const P256_PUBLIC_KEY_LENGTH: usize = 65;
/// FIPS 204 ML-DSA-65 encoded public key.
pub const MLDSA65_PUBLIC_KEY_LENGTH: usize = 1952;
/// FIPS 204 ML-DSA-65 signature.
pub const MLDSA65_SIGNATURE_LENGTH: usize = 3309;
/// `version || p256_public_key || mldsa65_public_key`.
pub const COMPOSITE_PUBLIC_KEY_LENGTH: usize =
    1 + P256_PUBLIC_KEY_LENGTH + MLDSA65_PUBLIC_KEY_LENGTH;
/// `version || p256_scalar || mldsa65_seed`. Software clients only.
const COMPOSITE_PRIVATE_KEY_LENGTH: usize = 1 + 32 + 32;

/// Errors from canonicalization or signing/verification.
#[derive(Debug, thiserror::Error)]
pub enum SigningError {
    #[error("invalid value signing input: {0}")]
    InvalidValue(&'static str),
    #[error("request serialization failed: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid signing private key")]
    InvalidPrivateKey,
    #[error("invalid signing public key")]
    InvalidPublicKey,
    #[error("invalid signature encoding")]
    InvalidSignatureEncoding,
    #[error("signature verification failed")]
    SignatureMismatch,
    #[error("invalid recipient commitment")]
    InvalidRecipientCommitment,
}

/// A freshly generated software signing key, both halves base64url (no padding).
pub struct SigningKeyPair {
    pub private_key: String,
    pub public_key: String,
}

/// Inputs to [`decision_signing_payload`]. Deliberately primitive (no `Device`
/// type) so the one function serves the server's verify path and every client's
/// sign path, including the UniFFI-bound Apple clients.
pub struct DecisionSigningInput<'a> {
    pub request_id: &'a str,
    pub request_digest: &'a str,
    pub option_id: &'a str,
    pub option_kind: &'a OptionKind,
    pub user_id: &'a str,
    pub device_id: &'a str,
    pub key_id: &'a str,
    pub nonce: &'a str,
    pub signed_at: &'a str,
    pub text: Option<&'a str>,
}

/// The canonical string a client signs to resolve a request. Field names,
/// order, and the trailing newline are part of the signing contract.
pub fn decision_signing_payload(input: DecisionSigningInput<'_>) -> String {
    [
        DECISION_PAYLOAD_VERSION.to_string(),
        format!("request_id:{}", input.request_id),
        format!("request_digest:{}", input.request_digest),
        format!("option_id:{}", input.option_id),
        format!("option_kind:{}", input.option_kind.as_str()),
        format!("user_id:{}", input.user_id),
        format!("device_id:{}", input.device_id),
        format!("key_id:{}", input.key_id),
        format!("nonce:{}", input.nonce),
        format!("signed_at:{}", input.signed_at),
        format!(
            "text_sha256:{}",
            sha256_hex(input.text.unwrap_or("").as_bytes())
        ),
        String::new(),
    ]
    .join("\n")
}

/// Frozen digest over the original line-snapshot request encoding (recipients
/// in the clear, tag `nod-request-v1`).
///
/// **Verification of stored signatures only, never issuance.** The server no
/// longer stamps this digest on any card and no new signature binds it. It is
/// kept byte-for-byte so decisions and audit records written before the digest
/// collapse still verify.
///
/// The snapshot includes the full recipient list, while per-user views filter
/// recipients down to the viewing user — so for multi-recipient requests the
/// digest a device view carried was server-attested (stamped from the full
/// snapshot before projection) rather than recomputable from the view alone.
pub fn request_digest_legacy_line_snapshot(request: &Request) -> Result<String, SigningError> {
    let options = request
        .options
        .iter()
        .map(|option| {
            serde_json::json!({
                "id": option.id,
                "label": option.label,
                "kind": option.kind.as_str(),
                "style": option.style,
                "requires_text": option.requires_text,
                "text_placeholder": option.text_placeholder,
                "destructive": option.destructive,
                "foreground": option.foreground,
            })
        })
        .collect::<Vec<_>>();
    let fields = serde_json::to_string(&request.fields)?;
    let links = serde_json::to_string(&request.links)?;
    let options = serde_json::to_string(&options)?;
    let snapshot = format!(
        concat!(
            "nod-request-v1\n",
            "request_id:{request_id}\n",
            "channel_id:{channel_id}\n",
            "recipients:{recipients}\n",
            "decision_resolution:{decision_resolution}\n",
            "title_sha256:{title}\n",
            "summary_sha256:{summary}\n",
            "body_markdown_sha256:{body}\n",
            "fields_sha256:{fields}\n",
            "links_sha256:{links}\n",
            "image_url:{image_url}\n",
            "dedupe_key:{dedupe_key}\n",
            "expires_at:{expires_at}\n",
            "created_at:{created_at}\n",
            "options_sha256:{options}\n"
        ),
        request_id = request.id,
        channel_id = request.channel_id,
        recipients = request.recipients.join(","),
        decision_resolution = request.decision_resolution.as_str(),
        title = sha256_hex(request.title.as_bytes()),
        summary = sha256_hex(request.summary.as_bytes()),
        body = sha256_hex(request.body_markdown.as_bytes()),
        fields = sha256_hex(fields.as_bytes()),
        links = sha256_hex(links.as_bytes()),
        image_url = request.image_url.as_deref().unwrap_or(""),
        dedupe_key = request.dedupe_key.as_deref().unwrap_or(""),
        expires_at = request
            .expires_at
            .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
            .unwrap_or_default(),
        created_at = request
            .created_at
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        options = sha256_hex(options.as_bytes()),
    );
    Ok(sha256_hex(snapshot.as_bytes()))
}

/// Salt remains on the server; exposing it would make small recipient lists
/// guessable. Preserve it with the original request for evidence export.
pub fn recipients_commitment(recipients: &[String], salt: &str) -> Result<String, SigningError> {
    let encoded = serde_json::to_string(&(salt, recipients))?;
    Ok(sha256_hex(
        format!("nod-recipients-v2\n{encoded}").as_bytes(),
    ))
}

/// Deprecated alias for [`request_digest_legacy_line_snapshot`]. Kept so older
/// call sites still compile; it must not be used for issuance.
#[deprecated(note = "verification of stored signatures only, never issuance")]
pub fn request_digest(request: &Request) -> Result<String, SigningError> {
    request_digest_legacy_line_snapshot(request)
}

/// Recompute the content digest of the current ordinary signing context. The
/// visible recipient list is a delivery view; only the immutable salted
/// commitment participates. Emits tag [`REQUEST_DIGEST_VERSION`]
/// (`nod-request-v1`).
pub fn request_digest_v1(request: &Request, commitment: &str) -> Result<String, SigningError> {
    structured_request_digest(request, commitment, REQUEST_DIGEST_VERSION)
}

/// Frozen structured encoding under its pre-collapse tag
/// ([`LEGACY_STRUCTURED_REQUEST_DIGEST_VERSION`], `nod-request-v2`).
///
/// **Verification of stored signatures only, never issuance.**
pub fn request_digest_legacy_structured_v2(
    request: &Request,
    commitment: &str,
) -> Result<String, SigningError> {
    structured_request_digest(
        request,
        commitment,
        LEGACY_STRUCTURED_REQUEST_DIGEST_VERSION,
    )
}

/// Deprecated alias for [`request_digest_v1`]. The function used to emit the
/// `nod-request-v2` tag; it now emits the collapsed `nod-request-v1` tag.
#[deprecated(note = "use request_digest_v1 (nod-request-v1)")]
pub fn request_digest_v2(request: &Request, commitment: &str) -> Result<String, SigningError> {
    request_digest_v1(request, commitment)
}

fn structured_request_digest(
    request: &Request,
    commitment: &str,
    version: &str,
) -> Result<String, SigningError> {
    if commitment.len() != 64 || !commitment.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(SigningError::InvalidRecipientCommitment);
    }
    // Structured encoding keeps free-form URLs and dedupe keys from changing
    // field boundaries. Delivery state and recipient projections are excluded.
    let content = serde_json::json!({
        "request_id": request.id,
        "channel_id": request.channel_id,
        "recipients_commitment": commitment,
        "decision_resolution": request.decision_resolution,
        "title": request.title,
        "summary": request.summary,
        "body_markdown": request.body_markdown,
        "fields": request.fields,
        "links": request.links,
        "image_url": request.image_url,
        "notification": request.notification,
        "dedupe_key": request.dedupe_key,
        "expires_at": request.expires_at.map(|value| value.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
        "created_at": request.created_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "callback_url": request.callback_url,
        "options": request.options,
    });
    Ok(sha256_hex(
        format!("{version}\n{}\n", serde_json::to_string(&content)?).as_bytes(),
    ))
}

/// Recompute the ordinary request digest for a received signing-context tag.
///
/// `nod-request-v1` selects the current structured encoder, `nod-request-v2`
/// (when the card has no `answer_field`) selects the pre-collapse structured
/// encoder. Any other tag returns `Ok(None)` so the caller keeps its existing
/// unsupported-version error. A context carrying `recipients_commitment` never
/// selects the legacy line snapshot; that encoder is only the no-context
/// fallback.
pub fn request_digest_for_version(
    request: &Request,
    version: &str,
    commitment: &str,
) -> Result<Option<String>, SigningError> {
    match version {
        REQUEST_DIGEST_VERSION => Ok(Some(request_digest_v1(request, commitment)?)),
        LEGACY_STRUCTURED_REQUEST_DIGEST_VERSION => Ok(Some(request_digest_legacy_structured_v2(
            request, commitment,
        )?)),
        _ => Ok(None),
    }
}

/// Whether a received card should be treated as the value variant. The card's
/// `answer_field` decides when content is available; the legacy value tag is
/// the fallback for content-stripped projections.
pub fn is_value_request(answer_field_present: bool, signing_version: Option<&str>) -> bool {
    answer_field_present
        || signing_version == Some(crate::value_signing::LEGACY_VALUE_REQUEST_DIGEST_VERSION)
}

// --- Signing crypto: P-256 and ML-DSA-65, both required ----------------------
//
//   public key  = version || p256 SEC1 uncompressed (65) || ML-DSA-65 key (1952)
//   signature   = version || u16_be(len) || p256 DER (len) || ML-DSA-65 sig (3309)
//   private key = version || p256 scalar (32) || ML-DSA-65 seed (32)
//
// All base64url without padding. The P-256 half signs LABEL || 0x00 || payload;
// the ML-DSA half signs payload with LABEL as its FIPS 204 context.

struct SoftwareKey {
    p256: SigningKey,
    mldsa: ml_dsa::SigningKey<MlDsa65>,
}

/// Generate a new software signing key. Clients backed by hardware keys (the
/// Secure Enclave) build their own public key and signature with
/// [`compose_public_key`] / [`compose_signature`]'s layout.
pub fn generate_signing_key() -> SigningKeyPair {
    let mut private_key = vec![COMPOSITE_VERSION];
    private_key.extend_from_slice(&SigningKey::random(&mut OsRng).to_bytes());
    let mut seed = [0u8; 32];
    OsRng.fill_bytes(&mut seed);
    private_key.extend_from_slice(&seed);
    let private_key = URL_SAFE_NO_PAD.encode(private_key);
    let public_key = public_key_for(&private_key).expect("freshly generated key is valid");
    SigningKeyPair {
        private_key,
        public_key,
    }
}

/// Derive the base64url composite public key for a base64url private key.
pub fn public_key_for(private_key_b64: &str) -> Result<String, SigningError> {
    let key = decode_signing_key(private_key_b64)?;
    compose_public_key(
        key.p256.verifying_key().to_encoded_point(false).as_bytes(),
        key.mldsa.expanded_key().verifying_key().encode().as_slice(),
    )
}

/// Sign a canonical payload with both keys, returning a base64url composite
/// signature.
pub fn sign_payload(private_key_b64: &str, payload: &[u8]) -> Result<String, SigningError> {
    let key = decode_signing_key(private_key_b64)?;
    let p256: Signature = key.p256.sign(&p256_signing_input(payload));
    // FIPS 204's deterministic variant: no reliance on the RNG at signing time.
    // Every payload carries a fresh nonce, so signatures still never repeat.
    let mldsa = key
        .mldsa
        .expanded_key()
        .sign_deterministic(payload, COMPOSITE_LABEL)
        .map_err(|_| SigningError::InvalidPrivateKey)?;
    compose_signature(p256.to_der().as_bytes(), mldsa.encode().as_slice())
}

/// Verify a base64url composite signature over a payload with a base64url
/// composite public key. Both the P-256 and the ML-DSA-65 signature must verify.
pub fn verify_payload(
    public_key_b64: &str,
    payload: &[u8],
    signature_b64: &str,
) -> Result<(), SigningError> {
    let (p256_key, mldsa_key) = decode_public_key(public_key_b64)?;
    let bytes = URL_SAFE_NO_PAD
        .decode(signature_b64)
        .map_err(|_| SigningError::InvalidSignatureEncoding)?;
    let (p256_der, mldsa_sig) =
        split_signature(&bytes).ok_or(SigningError::InvalidSignatureEncoding)?;
    let p256_sig =
        Signature::from_der(p256_der).map_err(|_| SigningError::InvalidSignatureEncoding)?;
    let mldsa_sig = ml_dsa::Signature::<MlDsa65>::try_from(mldsa_sig)
        .map_err(|_| SigningError::InvalidSignatureEncoding)?;
    // Check both before answering, so a failure does not say which half failed.
    let p256_ok = p256_key
        .verify(&p256_signing_input(payload), &p256_sig)
        .is_ok();
    let mldsa_ok = mldsa_key.verify_with_context(payload, COMPOSITE_LABEL, &mldsa_sig);
    if p256_ok && mldsa_ok {
        Ok(())
    } else {
        Err(SigningError::SignatureMismatch)
    }
}

/// Validate that a base64url string is a well-formed composite public key.
pub fn validate_public_key(public_key_b64: &str) -> Result<(), SigningError> {
    decode_public_key(public_key_b64).map(|_| ())
}

/// Join a P-256 SEC1 uncompressed public key and an ML-DSA-65 public key.
pub fn compose_public_key(p256_sec1: &[u8], mldsa65: &[u8]) -> Result<String, SigningError> {
    if p256_sec1.len() != P256_PUBLIC_KEY_LENGTH || mldsa65.len() != MLDSA65_PUBLIC_KEY_LENGTH {
        return Err(SigningError::InvalidPublicKey);
    }
    let encoded = URL_SAFE_NO_PAD.encode([&[COMPOSITE_VERSION], p256_sec1, mldsa65].concat());
    validate_public_key(&encoded)?;
    Ok(encoded)
}

/// Join a P-256 DER signature and an ML-DSA-65 signature.
pub fn compose_signature(p256_der: &[u8], mldsa65: &[u8]) -> Result<String, SigningError> {
    let der_len =
        u16::try_from(p256_der.len()).map_err(|_| SigningError::InvalidSignatureEncoding)?;
    if mldsa65.len() != MLDSA65_SIGNATURE_LENGTH {
        return Err(SigningError::InvalidSignatureEncoding);
    }
    Ok(URL_SAFE_NO_PAD.encode(
        [
            &[COMPOSITE_VERSION],
            der_len.to_be_bytes().as_slice(),
            p256_der,
            mldsa65,
        ]
        .concat(),
    ))
}

/// The bytes the P-256 half signs for `payload`.
pub fn p256_signing_input(payload: &[u8]) -> Vec<u8> {
    [COMPOSITE_LABEL, &[0], payload].concat()
}

fn split_signature(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (&version, rest) = bytes.split_first()?;
    let (der_len, rest) = rest.split_first_chunk::<2>()?;
    let der_len = usize::from(u16::from_be_bytes(*der_len));
    if version != COMPOSITE_VERSION || rest.len() != der_len + MLDSA65_SIGNATURE_LENGTH {
        return None;
    }
    Some(rest.split_at(der_len))
}

fn decode_signing_key(private_key_b64: &str) -> Result<SoftwareKey, SigningError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(private_key_b64)
        .map_err(|_| SigningError::InvalidPrivateKey)?;
    if bytes.len() != COMPOSITE_PRIVATE_KEY_LENGTH || bytes[0] != COMPOSITE_VERSION {
        return Err(SigningError::InvalidPrivateKey);
    }
    let seed = ml_dsa::Seed::try_from(&bytes[33..]).map_err(|_| SigningError::InvalidPrivateKey)?;
    Ok(SoftwareKey {
        p256: SigningKey::from_slice(&bytes[1..33]).map_err(|_| SigningError::InvalidPrivateKey)?,
        mldsa: ml_dsa::SigningKey::from_seed(&seed),
    })
}

/// `from_sec1_bytes` performs full point validation (rejecting off-curve keys).
fn decode_public_key(
    public_key_b64: &str,
) -> Result<(VerifyingKey, ml_dsa::VerifyingKey<MlDsa65>), SigningError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(public_key_b64)
        .map_err(|_| SigningError::InvalidPublicKey)?;
    if bytes.len() != COMPOSITE_PUBLIC_KEY_LENGTH || bytes[0] != COMPOSITE_VERSION {
        return Err(SigningError::InvalidPublicKey);
    }
    let (p256, mldsa) = bytes[1..].split_at(P256_PUBLIC_KEY_LENGTH);
    let mldsa = ml_dsa::EncodedVerifyingKey::<MlDsa65>::try_from(mldsa)
        .map_err(|_| SigningError::InvalidPublicKey)?;
    Ok((
        VerifyingKey::from_sec1_bytes(p256).map_err(|_| SigningError::InvalidPublicKey)?,
        ml_dsa::VerifyingKey::decode(&mldsa),
    ))
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Utc};

    use super::*;
    use crate::request::{
        CardField, CardLink, DecisionResolution, OptionKind, Request, RequestNotification,
        RequestOption, RequestStatus,
    };

    /// Frozen protocol vector: this exact payload was the signing contract the
    /// server and client independently reproduced before centralization. If it
    /// ever changes, existing decision signatures and audit records stop
    /// verifying — that must be a conscious, versioned protocol change.
    #[test]
    fn decision_payload_matches_frozen_contract() {
        let payload = decision_signing_payload(DecisionSigningInput {
            request_id: "request-1",
            request_digest: "server-provided-request-digest",
            option_id: "approve",
            option_kind: &OptionKind::Approve,
            user_id: "user-1",
            device_id: "device-1",
            key_id: "device-key-id",
            nonce: "unique-device-nonce",
            signed_at: "2026-05-31T12:00:00.000Z",
            text: Some("ship it"),
        });

        assert_eq!(
            payload,
            concat!(
                "nod-decision-v1\n",
                "request_id:request-1\n",
                "request_digest:server-provided-request-digest\n",
                "option_id:approve\n",
                "option_kind:approve\n",
                "user_id:user-1\n",
                "device_id:device-1\n",
                "key_id:device-key-id\n",
                "nonce:unique-device-nonce\n",
                "signed_at:2026-05-31T12:00:00.000Z\n",
                "text_sha256:bef4261f394bf71fd2b565cd76396ac9ed7953f9110c69ee49d7a82871238fbf\n"
            )
        );
    }

    /// Frozen protocol vector for the legacy line-snapshot digest. Pins the
    /// canonicalization (field order, the sha256s of title/summary/body/fields/
    /// links/options, and the millisecond RFC3339 timestamps) so the encoder
    /// that old signatures bind keeps reproducing its bytes exactly.
    #[test]
    fn legacy_line_snapshot_digest_matches_frozen_contract() {
        assert_eq!(
            request_digest_legacy_line_snapshot(&canonical_request()).unwrap(),
            "97e2edc559c47570f31c154f535ee6b019a509e998bf8a0c7f7b1cccb75d1f3f"
        );
    }

    /// The collapsed scheme is numbered to pair with the decision payload:
    /// ordinary requests are `nod-request-v1` + `nod-decision-v1`.
    #[test]
    fn ordinary_scheme_is_tagged_nod_request_v1() {
        assert_eq!(REQUEST_DIGEST_VERSION, "nod-request-v1");
        assert_eq!(DECISION_PAYLOAD_VERSION, "nod-decision-v1");
        assert_eq!(
            LEGACY_LINE_SNAPSHOT_REQUEST_DIGEST_VERSION,
            "nod-request-v1"
        );
        assert_eq!(LEGACY_STRUCTURED_REQUEST_DIGEST_VERSION, "nod-request-v2");
    }

    #[test]
    fn structured_digest_verifies_projected_content_without_recipients() {
        let mut request = canonical_request();
        let commitment = recipients_commitment(&request.recipients, "fixed-test-salt").unwrap();
        let expected = request_digest_v1(&request, &commitment).unwrap();
        // Independent of the historical vector: same canonical content, tag
        // collapsed from nod-request-v2 to nod-request-v1.
        assert_eq!(
            expected,
            "06c53fbaf4a4226869264374aa42042f1a92ee23707917e6e929f5e05a3cff9b"
        );
        request.recipients = vec!["owner".to_string()];
        assert_eq!(request_digest_v1(&request, &commitment).unwrap(), expected);
        request.title.push_str(" changed");
        assert_ne!(request_digest_v1(&request, &commitment).unwrap(), expected);
    }

    /// Old structured digests were tagged `nod-request-v2`; the same content
    /// must still reproduce that tag's frozen bytes for stored decisions.
    #[test]
    fn legacy_structured_digest_matches_frozen_contract() {
        let request = canonical_request();
        let commitment = recipients_commitment(&request.recipients, "fixed-test-salt").unwrap();
        assert_eq!(
            request_digest_legacy_structured_v2(&request, &commitment).unwrap(),
            "fdcd92dc9e5001b0cf171bdaf2f7d013f5898b2605c3d829f3e0f75aa2523dc3"
        );
    }

    #[test]
    fn version_dispatch_selects_only_known_request_encoders() {
        let request = canonical_request();
        let commitment = recipients_commitment(&request.recipients, "fixed-test-salt").unwrap();

        assert_eq!(
            request_digest_for_version(&request, REQUEST_DIGEST_VERSION, &commitment).unwrap(),
            Some(request_digest_v1(&request, &commitment).unwrap())
        );
        assert_eq!(
            request_digest_for_version(
                &request,
                LEGACY_STRUCTURED_REQUEST_DIGEST_VERSION,
                &commitment
            )
            .unwrap(),
            Some(request_digest_legacy_structured_v2(&request, &commitment).unwrap())
        );
        assert_eq!(
            request_digest_for_version(
                &request,
                crate::value_signing::LEGACY_VALUE_REQUEST_DIGEST_VERSION,
                &commitment
            )
            .unwrap(),
            None
        );
        assert_eq!(
            request_digest_for_version(&request, "nod-request-v999", &commitment).unwrap(),
            None
        );

        assert!(is_value_request(true, None));
        assert!(is_value_request(
            false,
            Some(crate::value_signing::LEGACY_VALUE_REQUEST_DIGEST_VERSION)
        ));
        assert!(!is_value_request(false, Some(REQUEST_DIGEST_VERSION)));
        assert!(!is_value_request(false, Some("nod-request-v999")));
    }

    #[test]
    fn recipient_commitment_binds_recipient_list_and_salt() {
        let recipients = canonical_request().recipients;
        let original = recipients_commitment(&recipients, "salt-a").unwrap();
        assert_ne!(
            original,
            recipients_commitment(&recipients, "salt-b").unwrap()
        );
        assert_ne!(
            original,
            recipients_commitment(&recipients[..1], "salt-a").unwrap()
        );
    }

    fn canonical_request() -> Request {
        Request {
            answer_field: None,
            id: "request-1".to_string(),
            request_id: "request-1".to_string(),
            channel_id: "deployments".to_string(),
            recipients: vec!["owner".to_string(), "platform".to_string()],
            decision_resolution: DecisionResolution::Shared,
            title: "Approve production deploy".to_string(),
            summary: "api-gateway v42 is ready".to_string(),
            body_markdown: "**Change:** roll forward api-gateway to v42.".to_string(),
            fields: vec![CardField {
                label: "Service".to_string(),
                value: "api-gateway".to_string(),
                style: None,
            }],
            links: vec![CardLink {
                label: "Diff".to_string(),
                url: "https://example.com/diff/42".to_string(),
            }],
            image_url: Some("https://example.com/canary.png".to_string()),
            notification: RequestNotification::default(),
            dedupe_key: Some("deploy:api-gateway:42".to_string()),
            expires_at: Some(
                DateTime::parse_from_rfc3339("2027-01-01T00:10:00Z")
                    .unwrap()
                    .with_timezone(&Utc),
            ),
            status: RequestStatus::Pending,
            created_at: DateTime::parse_from_rfc3339("2026-05-28T12:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
            updated_at: DateTime::parse_from_rfc3339("2026-05-28T12:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
            resolved_at: None,
            decision: None,
            decisions: Vec::new(),
            callback_url: Some("https://agent.example.com/nod/callback".to_string()),
            options: vec![RequestOption {
                id: "approve".to_string(),
                label: "Approve".to_string(),
                description: None,
                kind: OptionKind::Approve,
                style: "default".to_string(),
                requires_text: false,
                text_placeholder: None,
                destructive: false,
                foreground: false,
            }],
            request_digest: None,
            signing: None,
            card: None,
            // Advice must not change any of the frozen digest vectors above.
        }
    }

    #[test]
    fn sign_and_verify_round_trip() {
        let keys = generate_signing_key();
        let payload = b"nod-decision-v1\nrequest_id:r\n";
        let signature = sign_payload(&keys.private_key, payload).unwrap();
        verify_payload(&keys.public_key, payload, &signature).unwrap();
    }

    #[test]
    fn verify_rejects_tampered_payload() {
        let keys = generate_signing_key();
        let signature = sign_payload(&keys.private_key, b"original").unwrap();
        assert!(matches!(
            verify_payload(&keys.public_key, b"tampered", &signature).unwrap_err(),
            SigningError::SignatureMismatch
        ));
    }

    #[test]
    fn verify_rejects_another_keys_signature() {
        let a = generate_signing_key();
        let b = generate_signing_key();
        let signature = sign_payload(&a.private_key, b"msg").unwrap();
        assert!(matches!(
            verify_payload(&b.public_key, b"msg", &signature).unwrap_err(),
            SigningError::SignatureMismatch
        ));
    }

    #[test]
    fn public_key_for_matches_generated_pair() {
        let keys = generate_signing_key();
        assert_eq!(public_key_for(&keys.private_key).unwrap(), keys.public_key);
    }

    #[test]
    fn generated_public_key_is_composite() {
        let keys = generate_signing_key();
        validate_public_key(&keys.public_key).unwrap();
        let bytes = URL_SAFE_NO_PAD.decode(keys.public_key).unwrap();
        assert_eq!(bytes.len(), COMPOSITE_PUBLIC_KEY_LENGTH);
        assert_eq!(bytes[0], COMPOSITE_VERSION);
        assert_eq!(bytes[1], 4, "P-256 half is an uncompressed SEC1 point");
    }

    #[test]
    fn bare_p256_key_is_rejected() {
        let p256 = SigningKey::random(&mut OsRng);
        let bare = URL_SAFE_NO_PAD.encode(p256.verifying_key().to_encoded_point(false).as_bytes());
        assert!(matches!(
            validate_public_key(&bare).unwrap_err(),
            SigningError::InvalidPublicKey
        ));
    }

    /// Split a composite signature into (p256 DER, ML-DSA) halves.
    fn halves(signature: &str) -> (Vec<u8>, Vec<u8>) {
        let bytes = URL_SAFE_NO_PAD.decode(signature).unwrap();
        let (der, mldsa) = split_signature(&bytes).unwrap();
        (der.to_vec(), mldsa.to_vec())
    }

    #[test]
    fn verify_needs_both_halves_from_the_enrolled_key() {
        let ours = generate_signing_key();
        let theirs = generate_signing_key();
        let (our_p256, our_mldsa) = halves(&sign_payload(&ours.private_key, b"msg").unwrap());
        let (their_p256, their_mldsa) = halves(&sign_payload(&theirs.private_key, b"msg").unwrap());

        // A valid P-256 half with someone else's ML-DSA half, and the reverse.
        for (p256, mldsa) in [(&our_p256, &their_mldsa), (&their_p256, &our_mldsa)] {
            let mixed = compose_signature(p256, mldsa).unwrap();
            assert!(matches!(
                verify_payload(&ours.public_key, b"msg", &mixed).unwrap_err(),
                SigningError::SignatureMismatch
            ));
        }
        let whole = compose_signature(&our_p256, &our_mldsa).unwrap();
        verify_payload(&ours.public_key, b"msg", &whole).unwrap();
    }

    #[test]
    fn p256_half_is_domain_separated() {
        // A P-256 signature over the bare payload (what the retired
        // `p256_mldsa65_v1` scheme produced) is not a valid first half.
        let keys = generate_signing_key();
        let key = decode_signing_key(&keys.private_key).unwrap();
        let bare: Signature = key.p256.sign(b"msg");
        let (_, mldsa) = halves(&sign_payload(&keys.private_key, b"msg").unwrap());
        let forged = compose_signature(bare.to_der().as_bytes(), &mldsa).unwrap();
        assert!(matches!(
            verify_payload(&keys.public_key, b"msg", &forged).unwrap_err(),
            SigningError::SignatureMismatch
        ));
    }

    /// At post-quantum sizes: one changed bit in any byte of the 3.4 KB
    /// signature or the 2 KB public key, or a signature cut short, must fail.
    #[test]
    fn any_changed_byte_is_rejected() {
        let key = generate_signing_key();
        let sig = sign_payload(&key.private_key, b"msg").unwrap();
        let accepts = |public: &[u8], sig: &[u8]| {
            let [public, sig] = [public, sig].map(|bytes| URL_SAFE_NO_PAD.encode(bytes));
            verify_payload(&public, b"msg", &sig).is_ok()
        };
        let [public, sig] = [&key.public_key, &sig].map(|b64| URL_SAFE_NO_PAD.decode(b64).unwrap());
        assert!(accepts(&public, &sig));
        let flip = |bytes: &[u8], at: usize| {
            let mut bytes = bytes.to_vec();
            bytes[at] ^= 1 << (at % 8);
            bytes
        };
        std::thread::scope(|scope| {
            for part in 0..4 {
                let (public, sig, accepts, flip) = (&public, &sig, &accepts, &flip);
                scope.spawn(move || {
                    for at in (part..sig.len()).step_by(4) {
                        assert!(!accepts(public, &flip(sig, at)), "signature byte {at}");
                        assert!(!accepts(public, &sig[..at]), "signature cut at {at}");
                    }
                    for at in (part..public.len()).step_by(4) {
                        assert!(!accepts(&flip(public, at), sig), "public key byte {at}");
                    }
                });
            }
        });
    }

    #[test]
    fn malformed_signatures_are_rejected() {
        let keys = generate_signing_key();
        let good = URL_SAFE_NO_PAD
            .decode(sign_payload(&keys.private_key, b"msg").unwrap())
            .unwrap();
        let mut wrong_version = good.clone();
        wrong_version[0] = COMPOSITE_VERSION + 1;
        let mut trailing = good.clone();
        trailing.push(0);
        let truncated = good[..good.len() - 1].to_vec();
        let mut long_der = good.clone();
        long_der[1] = 0xff;
        for bad in [
            wrong_version,
            trailing,
            truncated,
            long_der,
            vec![],
            vec![1],
        ] {
            assert!(matches!(
                verify_payload(&keys.public_key, b"msg", &URL_SAFE_NO_PAD.encode(bad)).unwrap_err(),
                SigningError::InvalidSignatureEncoding
            ));
        }
    }

    /// A signature made by Apple CryptoKit with both keys in a Mac's Secure
    /// Enclave. Pins the layout, the P-256 prefix and the ML-DSA context
    /// against an independent implementation.
    #[test]
    fn verifies_a_secure_enclave_signature() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/secure-enclave-signature.json"
        ))
        .unwrap();
        let field = |name: &str| fixture[name].as_str().unwrap();
        let payload = field("payload").as_bytes();
        verify_payload(field("public_key"), payload, field("signature")).unwrap();
        assert!(verify_payload(field("public_key"), b"other", field("signature")).is_err());
    }
}
