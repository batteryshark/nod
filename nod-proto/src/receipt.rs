//! Deterministic, offline verification of a decision receipt against a pinned
//! device key.
//!
//! The server is not trusted here. Everything the verdict depends on is either
//! recomputed from the request the issuer received at create time or supplied
//! by the caller (the pinned keys and the clock). In particular the
//! `public_key` the server attaches to a signature record is ignored: a
//! compromised server could attach any key it likes to a forged receipt.
//!
//! What a passing verification establishes: a device holding the private half
//! of a pinned key signed exactly this option, on exactly this request content
//! (title, body, fields, links, options, recipients commitment, expiry …), with
//! this nonce and timestamp, and the server's recorded receipt is byte-for-byte
//! what the device signed. It does not establish that the nonce was unused
//! (replay is the server's job) or that the device key is still enrolled.

use chrono::{DateTime, Duration, SecondsFormat, Utc};

use crate::{
    card::{card_digest, card_matches, CARD_VERSION},
    decision::{Decision, DecisionSignatureRecord},
    request::{OptionKind, Request, RequestOption},
    signing::{
        decision_signing_payload, request_digest_legacy_line_snapshot,
        request_digest_legacy_structured_v2, request_digest_v1, verify_payload,
        DecisionSigningInput, SigningError, LEGACY_LINE_SNAPSHOT_REQUEST_DIGEST_VERSION,
        LEGACY_STRUCTURED_REQUEST_DIGEST_VERSION, REQUEST_DIGEST_VERSION,
    },
    value_signing::{
        decision_signing_payload_v2, value_request_digest, value_request_digest_legacy_v3,
        LEGACY_VALUE_REQUEST_DIGEST_VERSION, VALUE_DECISION_PAYLOAD_VERSION,
        VALUE_REQUEST_DIGEST_VERSION,
    },
    DECISION_SIGNING_ALGORITHM,
};

/// Default tolerance between the device's `signed_at` and the verifier's clock.
pub const DEFAULT_MAX_CLOCK_SKEW: Duration = Duration::minutes(10);

/// A device public key the caller trusts, recorded out of band (for example
/// from the admin devices list at enrollment time).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedKey {
    pub user_id: String,
    /// When set, the receipt's `actor_device_id` must match it too.
    pub device_id: Option<String>,
    pub key_id: String,
    /// Base64url (no padding) uncompressed SEC1 P-256 point.
    pub public_key: String,
}

/// Inputs to [`verify_decision_receipt`].
#[derive(Debug, Clone)]
pub struct ReceiptVerificationInput<'a> {
    /// The request exactly as returned by the create response
    /// (`CreatedDecisionRequest.request`), i.e. the content the issuer asked for.
    pub request: &'a Request,
    /// The decision as returned by `/decision` or `/wait`.
    pub decision: &'a Decision,
    pub pinned_keys: &'a [PinnedKey],
    /// The verifier's clock.
    pub now: DateTime<Utc>,
    /// Tolerance for `signed_at` versus `now`. `None` uses
    /// [`DEFAULT_MAX_CLOCK_SKEW`].
    pub max_clock_skew: Option<Duration>,
    /// When true a `signed_at` outside the tolerance is an error instead of a
    /// warning.
    pub strict_time: bool,
}

/// Which request digest encoder the receipt was found to bind. Version tags
/// are not unique across encoders (the legacy line snapshot and the current
/// structured encoder both carry `nod-request-v1`), so a verdict names the
/// encoder itself; see `docs/signing.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DigestEncoder {
    /// The stored card text itself, tagged `nod-card-v1`.
    Card,
    /// Current ordinary digest: structured content plus the salted
    /// `recipients_commitment`, tagged `nod-request-v1`.
    Structured,
    /// Current value digest: canonical content plus the `answer_field`, tagged
    /// `nod-request-v2`.
    Value,
    /// Historical line-snapshot digest with recipients in the clear, tagged
    /// `nod-request-v1`; the top-level `request_digest` of a full view.
    LegacyLineSnapshot,
    /// The structured encoder under its pre-collapse `nod-request-v2` tag.
    LegacyStructured,
    /// The value encoder under its pre-collapse `nod-request-v3` tag.
    LegacyValue,
}

impl DigestEncoder {
    /// Stable encoder name for reports.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::Structured => "structured",
            Self::Value => "value",
            Self::LegacyLineSnapshot => "legacy-line-snapshot",
            Self::LegacyStructured => "legacy-structured",
            Self::LegacyValue => "legacy-value",
        }
    }

    /// The version tag the encoder prefixes its bytes with.
    pub fn version(self) -> &'static str {
        match self {
            Self::Card => CARD_VERSION,
            Self::Structured => REQUEST_DIGEST_VERSION,
            Self::Value => VALUE_REQUEST_DIGEST_VERSION,
            Self::LegacyLineSnapshot => LEGACY_LINE_SNAPSHOT_REQUEST_DIGEST_VERSION,
            Self::LegacyStructured => LEGACY_STRUCTURED_REQUEST_DIGEST_VERSION,
            Self::LegacyValue => LEGACY_VALUE_REQUEST_DIGEST_VERSION,
        }
    }

    /// Whether the server still issues this encoder for new cards.
    pub fn is_current(self) -> bool {
        matches!(self, Self::Card | Self::Structured | Self::Value)
    }
}

/// The facts a passing verification established.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedReceipt {
    pub request_id: String,
    pub user_id: String,
    pub device_id: String,
    pub key_id: String,
    pub option_id: String,
    pub option_kind: OptionKind,
    pub request_digest: String,
    pub digest_encoder: DigestEncoder,
    pub signed_at: DateTime<Utc>,
    /// Non-fatal observations, e.g. clock skew outside the tolerance when
    /// `strict_time` is off.
    pub warnings: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ReceiptError {
    #[error("decision carries no signature")]
    MissingSignature,
    #[error("unsupported signature algorithm {0:?}")]
    UnsupportedAlgorithm(String),
    #[error("unsupported signature payload_version {0:?}")]
    UnsupportedPayloadVersion(String),
    #[error("unsupported request signing version {0:?}")]
    UnsupportedDigestVersion(String),
    #[error("value request carries no signing context to recompute its digest from")]
    MissingSigningContext,
    #[error("decision is for request {decision:?} but the created request is {request:?}")]
    RequestIdMismatch { request: String, decision: String },
    #[error("signature request_digest {found:?} matches none of the digests recomputed from the created request {expected:?}")]
    RequestDigestMismatch {
        expected: Vec<String>,
        found: String,
    },
    #[error("the created request's fields differ from the card text that was signed")]
    CardContentMismatch,
    #[error("decision has no actor_user_id or actor_device_id")]
    MissingActor,
    #[error("no pinned key for user {user_id:?} with key_id {key_id:?}")]
    UnknownKey { user_id: String, key_id: String },
    #[error("pinned key for {key_id:?} belongs to device {pinned:?}, receipt names {found:?}")]
    DeviceMismatch {
        key_id: String,
        pinned: String,
        found: String,
    },
    #[error("value request receipt has no answer_value")]
    MissingAnswerValue,
    #[error("ordinary request receipt carries an answer_value")]
    UnexpectedAnswerValue,
    #[error("recorded signing_payload differs from the payload rebuilt from the decision")]
    SigningPayloadMismatch,
    #[error("signature does not verify under the pinned key: {0}")]
    SignatureInvalid(SigningError),
    #[error("option {0:?} is not one of the created request's options")]
    UnknownOption(String),
    #[error(
        "option {option_id:?} is kind {expected:?} in the created request, receipt says {found:?}"
    )]
    OptionKindMismatch {
        option_id: String,
        expected: OptionKind,
        found: OptionKind,
    },
    #[error("signed_at {0:?} is not an RFC 3339 timestamp")]
    InvalidSignedAt(String),
    #[error("signed_at {signed_at} is {skew} from now ({now}); tolerance is {tolerance}")]
    ClockSkew {
        signed_at: DateTime<Utc>,
        now: DateTime<Utc>,
        skew: Duration,
        tolerance: Duration,
    },
    #[error("could not recompute request digest: {0}")]
    Digest(SigningError),
    #[error("could not rebuild signing payload: {0}")]
    Payload(SigningError),
}

/// Verify a decision receipt against the created request and a pinned key set.
///
/// See the module documentation for what a pass means. The check order is:
/// signature presence and algorithm, request id, request digest recomputed
/// from `request`, option membership and kind, actor and pinned key lookup,
/// timestamp parsing, canonical payload equality, P-256 verification, then
/// clock tolerance.
pub fn verify_decision_receipt(
    input: ReceiptVerificationInput<'_>,
) -> Result<VerifiedReceipt, ReceiptError> {
    let request = input.request;
    let decision = input.decision;
    let signature: &DecisionSignatureRecord = decision
        .signature
        .as_ref()
        .ok_or(ReceiptError::MissingSignature)?;
    if signature.algorithm != DECISION_SIGNING_ALGORITHM {
        return Err(ReceiptError::UnsupportedAlgorithm(
            signature.algorithm.clone(),
        ));
    }
    if decision.request_id != request.id
        || (!request.request_id.is_empty() && request.request_id != request.id)
    {
        return Err(ReceiptError::RequestIdMismatch {
            request: request.id.clone(),
            decision: decision.request_id.clone(),
        });
    }

    let (request_digest, digest_encoder) =
        match_request_digest(request, &signature.request_digest)?;
    let option = resolve_option(request, &decision.option_id)?;
    if option.kind != decision.option_kind {
        return Err(ReceiptError::OptionKindMismatch {
            option_id: decision.option_id.clone(),
            expected: option.kind.clone(),
            found: decision.option_kind.clone(),
        });
    }

    let (Some(user_id), Some(device_id)) = (
        decision.actor_user_id.as_deref(),
        decision.actor_device_id.as_deref(),
    ) else {
        return Err(ReceiptError::MissingActor);
    };
    let pinned = input
        .pinned_keys
        .iter()
        .find(|key| key.user_id == user_id && key.key_id == signature.key_id)
        .ok_or_else(|| ReceiptError::UnknownKey {
            user_id: user_id.to_string(),
            key_id: signature.key_id.clone(),
        })?;
    if let Some(pinned_device) = pinned.device_id.as_deref() {
        if pinned_device != device_id {
            return Err(ReceiptError::DeviceMismatch {
                key_id: signature.key_id.clone(),
                pinned: pinned_device.to_string(),
                found: device_id.to_string(),
            });
        }
    }

    let (rebuilt, signed_at) = rebuild_receipt_payload(
        request,
        decision,
        signature,
        &request_digest,
        user_id,
        device_id,
    )?;
    if rebuilt != signature.signing_payload {
        return Err(ReceiptError::SigningPayloadMismatch);
    }
    verify_payload(&pinned.public_key, rebuilt.as_bytes(), &signature.signature)
        .map_err(ReceiptError::SignatureInvalid)?;

    let mut warnings = Vec::new();
    let tolerance = input.max_clock_skew.unwrap_or(DEFAULT_MAX_CLOCK_SKEW);
    let skew = (input.now - signed_at).abs();
    if skew > tolerance {
        let error = ReceiptError::ClockSkew {
            signed_at,
            now: input.now,
            skew,
            tolerance,
        };
        if input.strict_time {
            return Err(error);
        }
        warnings.push(error.to_string());
    }
    if (decision.resolved_at - signed_at).abs() > tolerance {
        warnings.push(format!(
            "server resolved_at {} is {} from signed_at {}",
            decision.resolved_at,
            (decision.resolved_at - signed_at).abs(),
            signed_at
        ));
    }

    Ok(VerifiedReceipt {
        request_id: decision.request_id.clone(),
        user_id: user_id.to_string(),
        device_id: device_id.to_string(),
        key_id: signature.key_id.clone(),
        option_id: decision.option_id.clone(),
        option_kind: decision.option_kind.clone(),
        request_digest,
        digest_encoder,
        signed_at,
        warnings,
    })
}

fn rebuild_receipt_payload(
    request: &Request,
    decision: &Decision,
    signature: &DecisionSignatureRecord,
    request_digest: &str,
    user_id: &str,
    device_id: &str,
) -> Result<(String, DateTime<Utc>), ReceiptError> {
    let signed_at = DateTime::parse_from_rfc3339(&signature.signed_at)
        .map_err(|_| ReceiptError::InvalidSignedAt(signature.signed_at.clone()))?
        .with_timezone(&Utc);
    // The server canonicalises signed_at to millisecond UTC before building
    // the payload; mirror that so a non-canonical submission still rebuilds.
    let canonical_signed_at = signed_at.to_rfc3339_opts(SecondsFormat::Millis, true);
    let payload_input = DecisionSigningInput {
        request_id: &decision.request_id,
        request_digest,
        option_id: &decision.option_id,
        option_kind: &decision.option_kind,
        user_id,
        device_id,
        key_id: &signature.key_id,
        nonce: &signature.nonce,
        signed_at: &canonical_signed_at,
        text: decision.text.as_deref(),
    };
    let rebuilt = match signature.payload_version.as_deref() {
        None => {
            if decision.answer_value.is_some() || request.answer_field.is_some() {
                return Err(ReceiptError::UnexpectedAnswerValue);
            }
            // The signed lines are joined by line breaks, so a line break inside a value could make the answer to
            // one card read as an answer to another.
            let values = [
                payload_input.request_id,
                payload_input.option_id,
                payload_input.user_id,
                payload_input.device_id,
                payload_input.key_id,
                payload_input.nonce,
            ];
            if values.iter().any(|value| value.contains(char::is_control)) {
                return Err(ReceiptError::Payload(SigningError::InvalidValue(
                    "control character in a signed value",
                )));
            }
            decision_signing_payload(payload_input)
        }
        Some(VALUE_DECISION_PAYLOAD_VERSION) => {
            let answer = decision
                .answer_value
                .as_ref()
                .ok_or(ReceiptError::MissingAnswerValue)?;
            decision_signing_payload_v2(payload_input, answer).map_err(ReceiptError::Payload)?
        }
        Some(other) => {
            return Err(ReceiptError::UnsupportedPayloadVersion(other.to_string()));
        }
    };
    Ok((rebuilt, signed_at))
}

/// Recompute every digest the created request can legitimately have been
/// signed under and require the receipt's digest to be one of them.
///
/// Mirrors the server's acceptance rule: a card is the value variant iff it
/// carries an `answer_field`; a value card can only have been signed under a
/// value encoder (current or legacy) over the `recipients_commitment` from its
/// signing context, never the line snapshot. An ordinary card may have been
/// signed under the line snapshot (always recomputable from the content) or,
/// when it carries a commitment, under the structured encoder with either tag.
/// The context's own version tag only has to be one the scheme knows; which
/// encoder actually matched is reported.
fn match_request_digest(
    request: &Request,
    found: &str,
) -> Result<(String, DigestEncoder), ReceiptError> {
    const KNOWN_VERSIONS: [&str; 5] = [
        REQUEST_DIGEST_VERSION,
        VALUE_REQUEST_DIGEST_VERSION,
        LEGACY_LINE_SNAPSHOT_REQUEST_DIGEST_VERSION,
        LEGACY_STRUCTURED_REQUEST_DIGEST_VERSION,
        LEGACY_VALUE_REQUEST_DIGEST_VERSION,
    ];
    if let Some(text) = &request.card {
        if card_digest(text) == found {
            // The caller acts on the readable fields, so they must say what was signed.
            return if card_matches(request, text) {
                Ok((found.to_string(), DigestEncoder::Card))
            } else {
                Err(ReceiptError::CardContentMismatch)
            };
        }
    }
    let signing = request.signing.as_ref();
    if let Some(signing) = signing {
        if !KNOWN_VERSIONS.contains(&signing.version.as_str()) {
            return Err(ReceiptError::UnsupportedDigestVersion(
                signing.version.clone(),
            ));
        }
    }
    let commitment = signing.map(|signing| signing.recipients_commitment.as_str());
    let mut candidates: Vec<(String, DigestEncoder)> = Vec::with_capacity(3);
    if let Some(field) = request.answer_field.as_ref() {
        let commitment = commitment.ok_or(ReceiptError::MissingSigningContext)?;
        candidates.push((
            value_request_digest(request, commitment, field).map_err(ReceiptError::Digest)?,
            DigestEncoder::Value,
        ));
        candidates.push((
            value_request_digest_legacy_v3(request, commitment, field)
                .map_err(ReceiptError::Digest)?,
            DigestEncoder::LegacyValue,
        ));
    } else {
        if let Some(commitment) = commitment {
            candidates.push((
                request_digest_v1(request, commitment).map_err(ReceiptError::Digest)?,
                DigestEncoder::Structured,
            ));
            candidates.push((
                request_digest_legacy_structured_v2(request, commitment)
                    .map_err(ReceiptError::Digest)?,
                DigestEncoder::LegacyStructured,
            ));
        }
        candidates.push((
            request_digest_legacy_line_snapshot(request).map_err(ReceiptError::Digest)?,
            DigestEncoder::LegacyLineSnapshot,
        ));
    }
    candidates
        .iter()
        .find(|(digest, _)| digest == found)
        .cloned()
        .ok_or_else(|| ReceiptError::RequestDigestMismatch {
            expected: candidates.into_iter().map(|(digest, _)| digest).collect(),
            found: found.to_string(),
        })
}

/// The option a decision names, or the implicit `dismiss` an optionless
/// ordinary request accepts (mirrors the server's `implicit_dismiss_option`).
fn resolve_option(request: &Request, option_id: &str) -> Result<RequestOption, ReceiptError> {
    if let Some(option) = request.options.iter().find(|option| option.id == option_id) {
        return Ok(option.clone());
    }
    if request.options.is_empty() && request.answer_field.is_none() && option_id == "dismiss" {
        return Ok(RequestOption {
            id: "dismiss".to_string(),
            label: "Dismiss".to_string(),
            description: None,
            kind: OptionKind::Dismiss,
            style: "default".to_string(),
            requires_text: false,
            text_placeholder: None,
            destructive: false,
            foreground: false,
        });
    }
    Err(ReceiptError::UnknownOption(option_id.to_string()))
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::{
        request::{
            CardField, CardLink, DecisionResolution, RequestNotification, RequestSigningContext,
            RequestStatus,
        },
        signing::{generate_signing_key, recipients_commitment, sign_payload},
        AnswerField, AnswerValue,
    };

    const SALT: &str = "test-only-recipient-salt";

    fn created_request() -> Request {
        let mut request = Request {
            answer_field: None,
            id: "req-1".to_string(),
            request_id: "req-1".to_string(),
            channel_id: "deploys".to_string(),
            recipients: vec!["owner".to_string(), "platform".to_string()],
            decision_resolution: DecisionResolution::Shared,
            title: "Approve production deploy".to_string(),
            summary: "api-gateway v42".to_string(),
            body_markdown: "**Change:** roll forward.".to_string(),
            fields: vec![CardField {
                label: "Service".to_string(),
                value: "api-gateway".to_string(),
                style: None,
            }],
            links: vec![CardLink {
                label: "Diff".to_string(),
                url: "https://example.com/diff/42".to_string(),
            }],
            image_url: None,
            notification: RequestNotification::default(),
            dedupe_key: Some("deploy:42".to_string()),
            expires_at: None,
            status: RequestStatus::Pending,
            created_at: Utc.with_ymd_and_hms(2026, 5, 28, 12, 0, 0).unwrap(),
            updated_at: Utc.with_ymd_and_hms(2026, 5, 28, 12, 0, 0).unwrap(),
            resolved_at: None,
            decision: None,
            decisions: Vec::new(),
            callback_url: None,
            options: vec![
                RequestOption {
                    id: "approve".to_string(),
                    label: "Approve".to_string(),
                    description: None,
                    kind: OptionKind::Approve,
                    style: "default".to_string(),
                    requires_text: false,
                    text_placeholder: None,
                    destructive: false,
                    foreground: false,
                },
                RequestOption {
                    id: "reject".to_string(),
                    label: "Reject".to_string(),
                    description: None,
                    kind: OptionKind::Reject,
                    style: "default".to_string(),
                    requires_text: false,
                    text_placeholder: None,
                    destructive: false,
                    foreground: false,
                },
            ],
            request_digest: None,
            signing: None,
            card: None,
        };
        stamp(&mut request);
        request
    }

    /// Mirror the server's create-response projection: the legacy line-snapshot
    /// digest at the top level of an ordinary card plus the collapsed signing
    /// context (`nod-request-v1` ordinary, `nod-request-v2` value).
    fn stamp(request: &mut Request) {
        let commitment = recipients_commitment(&request.recipients, SALT).unwrap();
        if let Some(field) = request.answer_field.clone() {
            request.request_digest = None;
            request.signing = Some(RequestSigningContext {
                version: VALUE_REQUEST_DIGEST_VERSION.to_string(),
                recipients_commitment: commitment.clone(),
                request_digest: value_request_digest(request, &commitment, &field).unwrap(),
            });
        } else {
            request.request_digest = Some(request_digest_legacy_line_snapshot(request).unwrap());
            request.signing = Some(RequestSigningContext {
                version: REQUEST_DIGEST_VERSION.to_string(),
                recipients_commitment: commitment.clone(),
                request_digest: request_digest_v1(request, &commitment).unwrap(),
            });
        }
    }

    /// The create-response projection a pre-collapse server issued: the same
    /// content under the old `nod-request-v2` (ordinary) / `nod-request-v3`
    /// (value) tags.
    fn stamp_legacy(request: &mut Request) {
        let commitment = recipients_commitment(&request.recipients, SALT).unwrap();
        if let Some(field) = request.answer_field.clone() {
            request.request_digest = None;
            request.signing = Some(RequestSigningContext {
                version: LEGACY_VALUE_REQUEST_DIGEST_VERSION.to_string(),
                recipients_commitment: commitment.clone(),
                request_digest: value_request_digest_legacy_v3(request, &commitment, &field)
                    .unwrap(),
            });
        } else {
            request.request_digest = Some(request_digest_legacy_line_snapshot(request).unwrap());
            request.signing = Some(RequestSigningContext {
                version: LEGACY_STRUCTURED_REQUEST_DIGEST_VERSION.to_string(),
                recipients_commitment: commitment.clone(),
                request_digest: request_digest_legacy_structured_v2(request, &commitment).unwrap(),
            });
        }
    }

    fn value_request() -> Request {
        let mut request = created_request();
        request.answer_field = Some(AnswerField::Number {
            label: "Replicas".to_string(),
            default: AnswerValue::Number {
                decimal: "3".to_string(),
            },
        });
        stamp(&mut request);
        request
    }

    struct Signer {
        private_key: String,
        pinned: PinnedKey,
    }

    fn new_signer(user_id: &str, device_id: &str, key_id: &str) -> Signer {
        let key = generate_signing_key();
        Signer {
            private_key: key.private_key,
            pinned: PinnedKey {
                user_id: user_id.to_string(),
                device_id: Some(device_id.to_string()),
                key_id: key_id.to_string(),
                public_key: key.public_key,
            },
        }
    }

    /// Produce the decision the server would record for a device signing
    /// `option_id` on `request` under `digest`, the way a client does.
    fn sign_decision(
        signer: &Signer,
        request: &Request,
        digest: &str,
        option_id: &str,
        text: Option<&str>,
        answer: Option<&AnswerValue>,
    ) -> Decision {
        let option = request
            .options
            .iter()
            .find(|option| option.id == option_id)
            .cloned()
            .unwrap_or_else(|| resolve_option(request, option_id).unwrap());
        let signed_at = "2026-05-28T12:05:00.000Z";
        let input = DecisionSigningInput {
            request_id: &request.id,
            request_digest: digest,
            option_id,
            option_kind: &option.kind,
            user_id: &signer.pinned.user_id,
            device_id: signer.pinned.device_id.as_deref().unwrap(),
            key_id: &signer.pinned.key_id,
            nonce: "nonce-1",
            signed_at,
            text,
        };
        let (payload, payload_version) = match answer {
            Some(answer) => (
                decision_signing_payload_v2(input, answer).unwrap(),
                Some(VALUE_DECISION_PAYLOAD_VERSION.to_string()),
            ),
            None => (decision_signing_payload(input), None),
        };
        let signature = sign_payload(&signer.private_key, payload.as_bytes()).unwrap();
        Decision {
            answer_value: answer.cloned(),
            request_id: request.id.clone(),
            option_id: option.id.clone(),
            option_kind: option.kind.clone(),
            option_label: option.label.clone(),
            text: text.map(ToOwned::to_owned),
            actor_user_id: Some(signer.pinned.user_id.clone()),
            actor_device_id: signer.pinned.device_id.clone(),
            signature: Some(DecisionSignatureRecord {
                payload_version,
                key_id: signer.pinned.key_id.clone(),
                algorithm: DECISION_SIGNING_ALGORITHM.to_string(),
                nonce: "nonce-1".to_string(),
                signed_at: signed_at.to_string(),
                request_digest: digest.to_string(),
                signing_payload: payload,
                signature,
                verified: true,
                public_key: Some(signer.pinned.public_key.clone()),
            }),
            resolved_at: Utc.with_ymd_and_hms(2026, 5, 28, 12, 5, 1).unwrap(),
        }
    }

    fn verify(
        request: &Request,
        decision: &Decision,
        keys: &[PinnedKey],
    ) -> Result<VerifiedReceipt, ReceiptError> {
        verify_decision_receipt(ReceiptVerificationInput {
            request,
            decision,
            pinned_keys: keys,
            now: Utc.with_ymd_and_hms(2026, 5, 28, 12, 6, 0).unwrap(),
            max_clock_skew: None,
            strict_time: false,
        })
    }

    #[test]
    fn a_signature_over_the_card_text_verifies_only_with_matching_fields() {
        let mut request = created_request();
        let commitment = request
            .signing
            .as_ref()
            .unwrap()
            .recipients_commitment
            .clone();
        let text = crate::card_text(&request, &commitment).unwrap();
        // Any spelling of the same card is fine: the text is hashed as it is.
        let text = text.replacen('{', "{ ", 1);
        request.card = Some(text.clone());
        assert_eq!(
            match_request_digest(&request, &card_digest(&text))
                .unwrap()
                .1,
            DigestEncoder::Card
        );
        request.title.push('!');
        assert!(matches!(
            match_request_digest(&request, &card_digest(&text)),
            Err(ReceiptError::CardContentMismatch)
        ));
        request.card = Some(text.replace("api-gateway", "everything"));
        assert!(matches!(
            match_request_digest(&request, &card_digest(&text)),
            Err(ReceiptError::RequestDigestMismatch { .. })
        ));
    }

    /// A dishonest server shows another card whose id carries line breaks, and the person refuses it. The lines they
    /// signed must not pass for an approval of the card the sender asked about.
    #[test]
    fn a_refusal_of_a_crafted_card_is_not_an_approval_of_another() {
        let mut asked = created_request();
        // The sender's card says just what it asked; only the id, which the server picks, is odd.
        asked.id = "0199aaaa-bbbb-7ccc-8ddd-eeeeeeeeeeee\0".to_string();
        asked.request_id = asked.id.clone();
        let commitment = asked
            .signing
            .as_ref()
            .unwrap()
            .recipients_commitment
            .clone();
        let text = crate::card_text(&asked, &commitment).unwrap();
        asked.card = Some(text.clone());

        let who = "user_id:owner\ndevice_id:device-1\nkey_id:key-1\nnonce:";
        let mut shown = created_request();
        shown.title = "Something harmless".to_string();
        shown.id = format!(
            "{}\nrequest_digest:{}\noption_id:approve\noption_kind:approve\n{who}x",
            asked.id,
            card_digest(&text)
        );
        let signer = new_signer("owner", "device-1", "key-1");
        let refusal = sign_decision(&signer, &shown, "digest-of-shown", "reject", None, None);

        let mut forged = refusal.clone();
        forged.request_id = asked.id.clone();
        forged.option_id = "approve".to_string();
        forged.option_kind = OptionKind::Approve;
        let signature = forged.signature.as_mut().unwrap();
        signature.request_digest = card_digest(&text);
        signature.nonce = format!(
            "x\nrequest_digest:digest-of-shown\noption_id:reject\noption_kind:reject\n{who}nonce-1"
        );
        let result = verify(&asked, &forged, std::slice::from_ref(&signer.pinned));
        assert!(
            matches!(result, Err(ReceiptError::Payload(_))),
            "{result:?}"
        );
    }

    /// Frozen: a device signs this digest, so neither prefix nor hash may change.
    #[test]
    fn the_card_digest_is_frozen() {
        assert_eq!(
            card_digest("{}"),
            "9f79f2e7f82d6a49c959e6daaf3cbd12b5423cbef0798a6288c10862f408b077"
        );
    }

    #[test]
    fn verifies_a_legacy_line_snapshot_receipt() {
        let request = created_request();
        let signer = new_signer("owner", "device-1", "key-1");
        let digest = request.request_digest.clone().unwrap();
        let decision = sign_decision(&signer, &request, &digest, "approve", Some("ship it"), None);
        let verified = verify(&request, &decision, std::slice::from_ref(&signer.pinned)).unwrap();
        assert_eq!(verified.user_id, "owner");
        assert_eq!(verified.device_id, "device-1");
        assert_eq!(verified.key_id, "key-1");
        assert_eq!(verified.option_id, "approve");
        assert_eq!(verified.option_kind, OptionKind::Approve);
        assert_eq!(verified.digest_encoder, DigestEncoder::LegacyLineSnapshot);
        assert_eq!(verified.digest_encoder.version(), "nod-request-v1");
        assert!(!verified.digest_encoder.is_current());
        assert!(verified.warnings.is_empty(), "{:?}", verified.warnings);
    }

    #[test]
    fn verifies_a_structured_ordinary_receipt() {
        let request = created_request();
        let signer = new_signer("platform", "device-2", "key-2");
        let digest = request.signing.as_ref().unwrap().request_digest.clone();
        let decision = sign_decision(&signer, &request, &digest, "reject", None, None);
        let verified = verify(&request, &decision, std::slice::from_ref(&signer.pinned)).unwrap();
        assert_eq!(verified.digest_encoder, DigestEncoder::Structured);
        assert_eq!(verified.digest_encoder.version(), "nod-request-v1");
        assert!(verified.digest_encoder.is_current());
        assert_eq!(verified.option_kind, OptionKind::Reject);
    }

    #[test]
    fn verifies_a_legacy_structured_receipt_from_a_pre_collapse_card() {
        // Card issued by an older server: nod-request-v2 tag, no answer_field.
        let mut request = created_request();
        stamp_legacy(&mut request);
        let signer = new_signer("platform", "device-2", "key-2");
        let digest = request.signing.as_ref().unwrap().request_digest.clone();
        let decision = sign_decision(&signer, &request, &digest, "reject", None, None);
        let verified = verify(&request, &decision, std::slice::from_ref(&signer.pinned)).unwrap();
        assert_eq!(verified.digest_encoder, DigestEncoder::LegacyStructured);
        assert_eq!(verified.digest_encoder.version(), "nod-request-v2");
        assert!(!verified.digest_encoder.is_current());

        // The same card's line snapshot still verifies too, and the tag on the
        // context does not change which encoder a digest is matched against.
        let legacy = request.request_digest.clone().unwrap();
        let decision = sign_decision(&signer, &request, &legacy, "reject", None, None);
        let verified = verify(&request, &decision, std::slice::from_ref(&signer.pinned)).unwrap();
        assert_eq!(verified.digest_encoder, DigestEncoder::LegacyLineSnapshot);
    }

    #[test]
    fn a_context_never_selects_the_line_snapshot_for_a_value_card() {
        let request = value_request();
        let signer = new_signer("owner", "device-1", "key-1");
        let answer = AnswerValue::Number {
            decimal: "5".to_string(),
        };
        // A digest over the line snapshot of the same content is not a digest a
        // value card can be signed under.
        let line = request_digest_legacy_line_snapshot(&request).unwrap();
        let decision = sign_decision(&signer, &request, &line, "approve", None, Some(&answer));
        let error = verify(&request, &decision, std::slice::from_ref(&signer.pinned)).unwrap_err();
        let ReceiptError::RequestDigestMismatch { expected, .. } = error else {
            panic!("expected a digest mismatch, got {error}");
        };
        assert_eq!(expected.len(), 2);

        // Without a commitment there is nothing to recompute a value digest from.
        let mut bare = request.clone();
        bare.signing = None;
        let digest = request.signing.as_ref().unwrap().request_digest.clone();
        let decision = sign_decision(&signer, &request, &digest, "approve", None, Some(&answer));
        assert!(matches!(
            verify(&bare, &decision, std::slice::from_ref(&signer.pinned)).unwrap_err(),
            ReceiptError::MissingSigningContext
        ));
    }

    #[test]
    fn unknown_context_versions_are_refused() {
        let mut request = created_request();
        let signer = new_signer("owner", "device-1", "key-1");
        let digest = request.request_digest.clone().unwrap();
        let decision = sign_decision(&signer, &request, &digest, "approve", None, None);
        request.signing.as_mut().unwrap().version = "nod-request-v999".to_string();
        assert!(matches!(
            verify(&request, &decision, std::slice::from_ref(&signer.pinned)).unwrap_err(),
            ReceiptError::UnsupportedDigestVersion(version) if version == "nod-request-v999"
        ));
    }

    #[test]
    fn verifies_a_legacy_value_receipt_from_a_pre_collapse_card() {
        let mut request = value_request();
        stamp_legacy(&mut request);
        assert_eq!(request.signing.as_ref().unwrap().version, "nod-request-v3");
        let signer = new_signer("owner", "device-1", "key-1");
        let digest = request.signing.as_ref().unwrap().request_digest.clone();
        let answer = AnswerValue::Number {
            decimal: "5".to_string(),
        };
        let decision = sign_decision(&signer, &request, &digest, "approve", None, Some(&answer));
        let verified = verify(&request, &decision, std::slice::from_ref(&signer.pinned)).unwrap();
        assert_eq!(verified.digest_encoder, DigestEncoder::LegacyValue);
        assert_eq!(verified.digest_encoder.version(), "nod-request-v3");
        assert!(!verified.digest_encoder.is_current());
    }

    #[test]
    fn verifies_a_value_receipt() {
        let request = value_request();
        let signer = new_signer("owner", "device-1", "key-1");
        let digest = request.signing.as_ref().unwrap().request_digest.clone();
        let answer = AnswerValue::Number {
            decimal: "5".to_string(),
        };
        let decision = sign_decision(&signer, &request, &digest, "approve", None, Some(&answer));
        let verified = verify(&request, &decision, std::slice::from_ref(&signer.pinned)).unwrap();
        assert_eq!(verified.digest_encoder, DigestEncoder::Value);
        assert_eq!(verified.digest_encoder.version(), "nod-request-v2");
        assert!(verified.digest_encoder.is_current());

        let mut tampered = decision.clone();
        tampered.answer_value = Some(AnswerValue::Number {
            decimal: "50".to_string(),
        });
        assert!(matches!(
            verify(&request, &tampered, std::slice::from_ref(&signer.pinned)).unwrap_err(),
            ReceiptError::SigningPayloadMismatch
        ));
    }

    #[test]
    fn verifies_implicit_dismiss_on_optionless_request() {
        let mut request = created_request();
        request.options.clear();
        stamp(&mut request);
        let signer = new_signer("owner", "device-1", "key-1");
        let digest = request.request_digest.clone().unwrap();
        let decision = sign_decision(&signer, &request, &digest, "dismiss", None, None);
        let verified = verify(&request, &decision, std::slice::from_ref(&signer.pinned)).unwrap();
        assert_eq!(verified.option_kind, OptionKind::Dismiss);
    }

    #[test]
    fn null_signature_is_a_failure() {
        let request = created_request();
        let signer = new_signer("owner", "device-1", "key-1");
        let digest = request.request_digest.clone().unwrap();
        let mut decision = sign_decision(&signer, &request, &digest, "approve", None, None);
        decision.signature = None;
        assert!(matches!(
            verify(&request, &decision, std::slice::from_ref(&signer.pinned)).unwrap_err(),
            ReceiptError::MissingSignature
        ));
    }

    #[test]
    fn wrong_pinned_key_fails_and_server_supplied_public_key_is_ignored() {
        let request = created_request();
        let signer = new_signer("owner", "device-1", "key-1");
        let digest = request.request_digest.clone().unwrap();
        let decision = sign_decision(&signer, &request, &digest, "approve", None, None);

        // The record carries the real key, but only the pinned set counts.
        let mut other = new_signer("owner", "device-1", "key-1");
        other.pinned.public_key = generate_signing_key().public_key;
        assert!(matches!(
            verify(&request, &decision, std::slice::from_ref(&other.pinned)).unwrap_err(),
            ReceiptError::SignatureInvalid(SigningError::SignatureMismatch)
        ));

        // Conversely a forged record pointing at an attacker key never passes
        // when the pinned key is the real one.
        let attacker = new_signer("owner", "device-1", "key-1");
        let mut forged = sign_decision(&attacker, &request, &digest, "approve", None, None);
        forged.signature.as_mut().unwrap().public_key = Some(attacker.pinned.public_key.clone());
        assert!(matches!(
            verify(&request, &forged, std::slice::from_ref(&signer.pinned)).unwrap_err(),
            ReceiptError::SignatureInvalid(SigningError::SignatureMismatch)
        ));

        // Unknown (user, key_id) is reported as such.
        let unrelated = new_signer("someone-else", "device-9", "key-9");
        assert!(matches!(
            verify(&request, &decision, std::slice::from_ref(&unrelated.pinned)).unwrap_err(),
            ReceiptError::UnknownKey { .. }
        ));

        // A pinned device id that disagrees with the receipt fails too.
        let mut wrong_device = signer.pinned.clone();
        wrong_device.device_id = Some("device-other".to_string());
        assert!(matches!(
            verify(&request, &decision, &[wrong_device]).unwrap_err(),
            ReceiptError::DeviceMismatch { .. }
        ));
    }

    #[test]
    fn tampered_title_fails_the_digest_check() {
        let request = created_request();
        let signer = new_signer("owner", "device-1", "key-1");
        let digest = request.request_digest.clone().unwrap();
        let decision = sign_decision(&signer, &request, &digest, "approve", None, None);
        let mut shown = request.clone();
        shown.title = "Approve production deploy (and delete the database)".to_string();
        assert!(matches!(
            verify(&shown, &decision, std::slice::from_ref(&signer.pinned)).unwrap_err(),
            ReceiptError::RequestDigestMismatch { .. }
        ));
    }

    #[test]
    fn tampered_option_fails() {
        let request = created_request();
        let signer = new_signer("owner", "device-1", "key-1");
        let digest = request.request_digest.clone().unwrap();
        let decision = sign_decision(&signer, &request, &digest, "reject", None, None);

        // Server rewrites the recorded option to "approve" but cannot re-sign.
        let mut flipped = decision.clone();
        flipped.option_id = "approve".to_string();
        flipped.option_kind = OptionKind::Approve;
        assert!(matches!(
            verify(&request, &flipped, std::slice::from_ref(&signer.pinned)).unwrap_err(),
            ReceiptError::SigningPayloadMismatch
        ));

        // Server rewrites the recorded kind only.
        let mut kind_only = decision.clone();
        kind_only.option_kind = OptionKind::Approve;
        assert!(matches!(
            verify(&request, &kind_only, std::slice::from_ref(&signer.pinned)).unwrap_err(),
            ReceiptError::OptionKindMismatch { .. }
        ));

        // Option that was never offered.
        let mut unknown = decision.clone();
        unknown.option_id = "deploy_everything".to_string();
        assert!(matches!(
            verify(&request, &unknown, std::slice::from_ref(&signer.pinned)).unwrap_err(),
            ReceiptError::UnknownOption(_)
        ));
    }

    #[test]
    fn tampered_text_and_payload_fail() {
        let request = created_request();
        let signer = new_signer("owner", "device-1", "key-1");
        let digest = request.request_digest.clone().unwrap();
        let decision = sign_decision(&signer, &request, &digest, "approve", Some("yes"), None);

        let mut text = decision.clone();
        text.text = Some("yes, and also rm -rf".to_string());
        assert!(matches!(
            verify(&request, &text, std::slice::from_ref(&signer.pinned)).unwrap_err(),
            ReceiptError::SigningPayloadMismatch
        ));

        // A payload that matches the fields but was never signed.
        let mut unsigned = decision.clone();
        unsigned.signature.as_mut().unwrap().signature = sign_payload(
            &generate_signing_key().private_key,
            decision
                .signature
                .as_ref()
                .unwrap()
                .signing_payload
                .as_bytes(),
        )
        .unwrap();
        assert!(matches!(
            verify(&request, &unsigned, std::slice::from_ref(&signer.pinned)).unwrap_err(),
            ReceiptError::SignatureInvalid(_)
        ));

        let mut algorithm = decision.clone();
        algorithm.signature.as_mut().unwrap().algorithm = "ed25519".to_string();
        assert!(matches!(
            verify(&request, &algorithm, std::slice::from_ref(&signer.pinned)).unwrap_err(),
            ReceiptError::UnsupportedAlgorithm(_)
        ));

        let mut other_request = decision.clone();
        other_request.request_id = "req-2".to_string();
        assert!(matches!(
            verify(
                &request,
                &other_request,
                std::slice::from_ref(&signer.pinned)
            )
            .unwrap_err(),
            ReceiptError::RequestIdMismatch { .. }
        ));
    }

    #[test]
    fn clock_skew_warns_by_default_and_fails_when_strict() {
        let request = created_request();
        let signer = new_signer("owner", "device-1", "key-1");
        let digest = request.request_digest.clone().unwrap();
        let decision = sign_decision(&signer, &request, &digest, "approve", None, None);
        let later = Utc.with_ymd_and_hms(2026, 5, 29, 12, 0, 0).unwrap();
        let lenient = verify_decision_receipt(ReceiptVerificationInput {
            request: &request,
            decision: &decision,
            pinned_keys: std::slice::from_ref(&signer.pinned),
            now: later,
            max_clock_skew: None,
            strict_time: false,
        })
        .unwrap();
        assert_eq!(lenient.warnings.len(), 1, "{:?}", lenient.warnings);
        assert!(matches!(
            verify_decision_receipt(ReceiptVerificationInput {
                request: &request,
                decision: &decision,
                pinned_keys: std::slice::from_ref(&signer.pinned),
                now: later,
                max_clock_skew: Some(Duration::hours(1)),
                strict_time: true,
            })
            .unwrap_err(),
            ReceiptError::ClockSkew { .. }
        ));
    }

    #[test]
    fn non_canonical_signed_at_still_rebuilds_the_canonical_payload() {
        let request = created_request();
        let signer = new_signer("owner", "device-1", "key-1");
        let digest = request.request_digest.clone().unwrap();
        let mut decision = sign_decision(&signer, &request, &digest, "approve", None, None);
        // Same instant, different spelling: the server records what the client
        // sent but signs over the millisecond-UTC form.
        decision.signature.as_mut().unwrap().signed_at = "2026-05-28T14:05:00+02:00".to_string();
        verify(&request, &decision, std::slice::from_ref(&signer.pinned)).unwrap();
    }
}
