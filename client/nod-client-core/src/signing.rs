use anyhow::{anyhow, Result};
use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::models::{DecisionSignature, DeviceSigningKey, OptionKind, Request, RequestOption};

/// The decision-signing algorithm id, mirrored from nod-proto.
pub const DECISION_SIGNING_ALGORITHM: &str = nod_proto::DECISION_SIGNING_ALGORITHM;

const IMPLICIT_DISMISS_OPTION_ID: &str = "dismiss";

/// User-facing refusal when the request to be signed is not the one the user
/// reviewed (missing or mismatched rendered digest).
pub const REQUEST_CHANGED_ERROR: &str = "Request changed. Review it again before answering.";

/// The digest a request copy asserts for itself: the private signing context's
/// digest when present, else the legacy top-level `request_digest`. This is
/// what the UI renders and what every submit must echo back as the expected
/// digest.
pub fn asserted_request_digest(request: &Request) -> Option<&str> {
    request
        .signing
        .as_ref()
        .map(|context| context.request_digest.as_str())
        .or(request.request_digest.as_deref())
}

/// A locally stored software signing key (key id + base64url private key). The
/// cryptography lives in `nod-proto`; this just wraps the stored key material
/// and orchestrates option resolution and nonce/timestamp generation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredSigningKey {
    pub key_id: String,
    pub private_key: String,
}

impl StoredSigningKey {
    pub fn generate() -> Self {
        let keypair = nod_proto::generate_signing_key();
        Self {
            key_id: uuid::Uuid::new_v4().to_string(),
            private_key: keypair.private_key,
        }
    }
}

/// A device's decision-signing primitive. The software path
/// (`StoredSigningKey`, used by the TUI + desktop) and the Apple Secure Enclave
/// path (a foreign signer reached over UniFFI) both implement this; the runtime
/// never cares which it holds. The trait is deliberately *just* the primitive —
/// identity (`key_id`/`algorithm`/`public_key`) and "sign these bytes" — while
/// `build_decision_signature` owns the security-critical orchestration (digest
/// recompute, option resolution, nonce/timestamp, canonical payload).
pub trait DeviceSigner: Send + Sync {
    /// The server-registered key id echoed back in every decision.
    fn key_id(&self) -> String;
    /// The signature algorithm id. Both paths sign with P-256 and ML-DSA-65.
    fn algorithm(&self) -> String {
        DECISION_SIGNING_ALGORITHM.to_string()
    }
    /// base64url composite public key, sent at enrollment.
    fn public_key(&self) -> Result<String>;
    /// Sign the canonical decision payload bytes; returns a base64url DER ECDSA
    /// signature. For the Secure Enclave this is the only step that crosses into
    /// hardware — the bytes are built in Rust and never leave as a private key.
    fn sign(&self, payload: &[u8]) -> Result<String>;

    /// The public key bundle registered with the server at enrollment, built
    /// uniformly from any signer's identity.
    fn device_signing_key(&self) -> Result<DeviceSigningKey> {
        Ok(DeviceSigningKey {
            key_id: self.key_id(),
            algorithm: self.algorithm(),
            public_key: self.public_key()?,
        })
    }
}

impl DeviceSigner for StoredSigningKey {
    fn key_id(&self) -> String {
        self.key_id.clone()
    }

    fn public_key(&self) -> Result<String> {
        Ok(nod_proto::public_key_for(&self.private_key)?)
    }

    fn sign(&self, payload: &[u8]) -> Result<String> {
        Ok(nod_proto::sign_payload(&self.private_key, payload)?)
    }
}

/// Build a verified `DecisionSignature` for exactly the ordinary `request` copy
/// the caller holds (its own asserted digest is the expected one), using any
/// `DeviceSigner`.
///
/// This is the single security-critical path shared by every platform: it
/// refuses to sign unless it can reproduce the request digest from the content
/// it received (defense in depth against a server lying about what is being
/// approved), resolves the option, stamps a fresh nonce + timestamp, builds the
/// canonical `nod-proto` payload, and asks the signer to sign those exact bytes.
/// Runtime submit paths go through `build_value_decision_signature` instead,
/// passing the digest of the copy the UI rendered.
pub fn build_decision_signature(
    signer: &dyn DeviceSigner,
    request: DecisionSigningRequest<'_>,
) -> Result<DecisionSignature> {
    let expected_digest = asserted_request_digest(request.request);
    build_value_decision_signature(signer, request, None, expected_digest)
}

/// Build a signature over `request`, refusing unless `expected_digest` — the
/// digest of the request the user actually saw — is present and equal to the
/// digest this copy asserts. Every caller must pass the rendered digest; a
/// copy re-fetched from the server is never trusted on its own.
pub fn build_value_decision_signature(
    signer: &dyn DeviceSigner,
    request: DecisionSigningRequest<'_>,
    answer: Option<&nod_proto::AnswerValue>,
    expected_digest: Option<&str>,
) -> Result<DecisionSignature> {
    if let Some(field) = &request.request.answer_field {
        field.validate().map_err(|e| anyhow!(e))?;
        field
            .validate_value(answer.ok_or_else(|| anyhow!("explicit answer_value required"))?)
            .map_err(|e| anyhow!(e))?;
    } else if answer.is_some() {
        return Err(anyhow!("ordinary request does not accept answer_value"));
    }
    // Only sign a request whose digest we can reproduce from the content we
    // hold, rather than trusting the digest the server asserted. The encoder
    // follows the received tag; an unknown tag keeps the unsupported-version
    // error.
    let (request_digest, recomputed) =
        if let Some(context) = &request.request.signing {
            let recomputed = if let Some(field) = &request.request.answer_field {
                nod_proto::value_signing::value_request_digest_for_version(
                    request.request,
                    &context.version,
                    &context.recipients_commitment,
                    field,
                )?
            } else {
                nod_proto::request_digest_for_version(
                    request.request,
                    &context.version,
                    &context.recipients_commitment,
                )?
            };
            match recomputed {
                Some(recomputed) => (context.request_digest.as_str(), recomputed),
                None => {
                    return Err(anyhow!(
                        "unsupported request signing version: {}",
                        context.version
                    ))
                }
            }
        } else {
            (
                request.request.request_digest.as_deref().ok_or_else(|| {
                    anyhow!("request digest is missing for {}", request.request.id)
                })?,
                nod_proto::request_digest_legacy_line_snapshot(request.request)?,
            )
        };
    // Bind the signature to what the user reviewed: the caller must echo the
    // rendered copy's digest, and this copy must carry the same one. Without
    // it a server could show one request and serve another at submit time.
    if expected_digest.is_none_or(str::is_empty) || expected_digest != Some(request_digest) {
        return Err(anyhow!(REQUEST_CHANGED_ERROR));
    }
    if recomputed != request_digest {
        return Err(anyhow!(
            "request digest does not match request content for {}",
            request.request.id
        ));
    }
    let option = option_for(request.request, request.option_id)?;
    let nonce = uuid::Uuid::new_v4().to_string();
    let signed_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let text = request.text.and_then(trimmed_text);
    let key_id = signer.key_id();
    let input = nod_proto::DecisionSigningInput {
        request_id: &request.request.id,
        request_digest,
        option_id: option.id,
        option_kind: option.kind,
        user_id: request.user_id,
        device_id: request.device_id,
        key_id: &key_id,
        nonce: &nonce,
        signed_at: &signed_at,
        text,
    };
    let payload = if let Some(answer) = answer {
        nod_proto::value_signing::decision_signing_payload_v2(input, answer)?
    } else {
        nod_proto::decision_signing_payload(input)
    };
    let signature = signer.sign(payload.as_bytes())?;
    Ok(DecisionSignature {
        payload_version: answer
            .map(|_| nod_proto::value_signing::VALUE_DECISION_PAYLOAD_VERSION.to_string()),
        key_id,
        algorithm: signer.algorithm(),
        nonce,
        signed_at,
        request_digest: request_digest.to_string(),
        signature,
    })
}

#[derive(Debug, Clone, Copy)]
pub struct DecisionSigningRequest<'a> {
    pub request: &'a Request,
    pub option_id: &'a str,
    pub text: Option<&'a str>,
    pub user_id: &'a str,
    pub device_id: &'a str,
}

/// Identity of a host-provisioned hardware key (Apple Secure Enclave). The
/// private key never crosses this boundary — only the id the server registers
/// and the public key it verifies against.
#[derive(Debug, Clone)]
pub struct ForeignSignerKey {
    pub key_id: String,
    /// base64url composite public key.
    pub public_key: String,
}

/// A host-owned signing backend (the Apple Secure Enclave). The runtime calls
/// out to it instead of generating/persisting a software key, so the Apple apps
/// keep non-exportable hardware keys while still using all of nod-client-core.
/// Keyed by server profile id because each enrolled server has its own device
/// key. Implemented in `nod-client-ffi` by a UniFFI foreign callback to Swift.
pub trait ForeignSigner: Send + Sync {
    /// Create (or fetch) the hardware key for a freshly enrolled profile and
    /// return its public identity to register with the server.
    fn provision(&self, profile_id: &str) -> Result<ForeignSignerKey>;
    /// The existing hardware key for a profile, or `None` if there is none
    /// (in which case decisions for that server cannot be signed).
    fn signing_key(&self, profile_id: &str) -> Result<Option<ForeignSignerKey>>;
    /// Sign the canonical decision payload bytes with the profile's hardware key
    /// (base64url DER ECDSA). The bytes are built in Rust by
    /// `build_decision_signature`.
    fn sign(&self, profile_id: &str, payload: &[u8]) -> Result<String>;
    /// Drop the hardware key when a server is forgotten.
    fn remove(&self, profile_id: &str) -> Result<()>;
}

/// Adapts a `ForeignSigner` + a specific profile's resolved key into a
/// `DeviceSigner`, so `build_decision_signature` treats hardware and software
/// keys identically.
pub struct ForeignDeviceSigner {
    pub backend: std::sync::Arc<dyn ForeignSigner>,
    pub profile_id: String,
    pub key: ForeignSignerKey,
}

impl DeviceSigner for ForeignDeviceSigner {
    fn key_id(&self) -> String {
        self.key.key_id.clone()
    }

    fn public_key(&self) -> Result<String> {
        Ok(self.key.public_key.clone())
    }

    fn sign(&self, payload: &[u8]) -> Result<String> {
        self.backend.sign(&self.profile_id, payload)
    }
}

#[derive(Debug, Clone, Copy)]
struct OptionRef<'a> {
    id: &'a str,
    kind: &'a OptionKind,
}

impl<'a> From<&'a RequestOption> for OptionRef<'a> {
    fn from(option: &'a RequestOption) -> Self {
        Self {
            id: &option.id,
            kind: &option.kind,
        }
    }
}

fn option_for<'a>(request: &'a Request, option_id: &'a str) -> Result<OptionRef<'a>> {
    if let Some(option) = request.options.iter().find(|option| option.id == option_id) {
        return Ok(option.into());
    }

    // The UI can synthesize a dismiss button for optionless requests. The server
    // still verifies that submission against the same canonical payload shape.
    if request.answer_field.is_none()
        && option_id == IMPLICIT_DISMISS_OPTION_ID
        && request.options.is_empty()
    {
        return Ok(OptionRef {
            id: IMPLICIT_DISMISS_OPTION_ID,
            kind: &OptionKind::Dismiss,
        });
    }
    Err(anyhow!(
        "option {option_id} is not available for {}",
        request.id
    ))
}

fn trimmed_text(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::models::{DecisionResolution, RequestStatus};

    fn request() -> Request {
        let mut request = Request {
            answer_field: None,
            id: "request-1".to_string(),
            request_id: "request-1".to_string(),
            channel_id: "default".to_string(),
            recipients: Vec::new(),
            decision_resolution: DecisionResolution::Shared,
            title: "Deploy".to_string(),
            summary: String::new(),
            body_markdown: String::new(),
            fields: Vec::new(),
            links: Vec::new(),
            image_url: None,
            notification: Default::default(),
            dedupe_key: None,
            expires_at: None,
            status: RequestStatus::Pending,
            created_at: Utc.with_ymd_and_hms(2026, 5, 28, 12, 0, 0).unwrap(),
            updated_at: Utc.with_ymd_and_hms(2026, 5, 28, 12, 0, 0).unwrap(),
            resolved_at: None,
            decision: None,
            decisions: Vec::new(),
            callback_url: None,
            options: vec![RequestOption {
                id: "approve".to_string(),
                label: "Approve".to_string(),
                kind: OptionKind::Approve,
                style: "default".to_string(),
                requires_text: false,
                text_placeholder: None,
                destructive: false,
                foreground: false,
            }],
            request_digest: None,
            signing: None,
            risk_advice: None,
        };
        request.request_digest =
            Some(nod_proto::request_digest_legacy_line_snapshot(&request).unwrap());
        request
    }

    #[test]
    fn optionless_requests_can_still_dismiss() {
        let mut request = request();
        request.options.clear();

        let option = option_for(&request, IMPLICIT_DISMISS_OPTION_ID)
            .expect("implicit dismiss should be available");

        assert_eq!(option.id, IMPLICIT_DISMISS_OPTION_ID);
        assert_eq!(*option.kind, OptionKind::Dismiss);
    }

    #[test]
    fn blank_decision_text_is_signed_as_empty() {
        assert_eq!(trimmed_text("  \n\t  "), None);
    }

    #[test]
    fn value_guards_run_before_signer_and_legacy_entry_refuses_v3() {
        struct NeverSign;
        impl DeviceSigner for NeverSign {
            fn key_id(&self) -> String {
                "test".into()
            }
            fn public_key(&self) -> Result<String> {
                panic!("must not ask signer")
            }
            fn sign(&self, _: &[u8]) -> Result<String> {
                panic!("must not sign invalid card")
            }
        }
        let mut card = request();
        card.answer_field = Some(nod_proto::AnswerField::Number {
            label: "Count".into(),
            default: nod_proto::AnswerValue::Number {
                decimal: "4".into(),
            },
        });
        let digest = nod_proto::value_signing::value_request_digest_legacy_v3(
            &card,
            &"a".repeat(64),
            card.answer_field.as_ref().unwrap(),
        )
        .unwrap();
        card.signing = Some(nod_proto::RequestSigningContext {
            version: nod_proto::value_signing::LEGACY_VALUE_REQUEST_DIGEST_VERSION.into(),
            recipients_commitment: "a".repeat(64),
            request_digest: digest.clone(),
        });
        let input = DecisionSigningRequest {
            request: &card,
            option_id: "approve",
            text: None,
            user_id: "user",
            device_id: "device",
        };
        assert!(build_decision_signature(&NeverSign, input).is_err());
        assert!(build_value_decision_signature(
            &NeverSign,
            input,
            Some(&nod_proto::AnswerValue::Number {
                decimal: "1.50".into()
            }),
            Some(&digest)
        )
        .is_err());
        assert!(build_value_decision_signature(
            &NeverSign,
            input,
            Some(&nod_proto::AnswerValue::Number {
                decimal: "4".into()
            }),
            Some("changed")
        )
        .is_err());
        card.answer_field = Some(nod_proto::AnswerField::Number {
            label: "Count".into(),
            default: nod_proto::AnswerValue::Number {
                decimal: "5".into(),
            },
        });
        assert!(build_value_decision_signature(
            &NeverSign,
            DecisionSigningRequest {
                request: &card,
                option_id: "approve",
                text: None,
                user_id: "user",
                device_id: "device"
            },
            Some(&nod_proto::AnswerValue::Number {
                decimal: "4".into()
            }),
            Some(&digest)
        )
        .is_err());
        card.answer_field = None; // Legacy delivery placeholder still carries v3 context.
        assert!(build_decision_signature(
            &NeverSign,
            DecisionSigningRequest {
                request: &card,
                option_id: "approve",
                text: None,
                user_id: "user",
                device_id: "device"
            }
        )
        .is_err());
    }

    #[test]
    fn ordinary_requests_require_the_rendered_digest() {
        let request = request();
        let key = StoredSigningKey::generate();
        let input = DecisionSigningRequest {
            request: &request,
            option_id: "approve",
            text: None,
            user_id: "user-1",
            device_id: "device-1",
        };
        for expected in [None, Some(""), Some("not-what-the-user-saw")] {
            let error = build_value_decision_signature(&key, input, None, expected)
                .expect_err("ordinary request must not sign without the rendered digest");
            assert_eq!(error.to_string(), REQUEST_CHANGED_ERROR);
        }
        let rendered = asserted_request_digest(&request).unwrap().to_string();
        let signature = build_value_decision_signature(&key, input, None, Some(&rendered))
            .expect("the rendered digest signs");
        assert_eq!(signature.request_digest, rendered);
    }

    #[test]
    fn private_requests_require_the_rendered_signing_digest() {
        let mut request = request();
        let commitment =
            nod_proto::recipients_commitment(&request.recipients, "test-salt").unwrap();
        request.signing = Some(nod_proto::RequestSigningContext {
            version: nod_proto::REQUEST_DIGEST_VERSION.to_string(),
            request_digest: nod_proto::request_digest_v1(&request, &commitment).unwrap(),
            recipients_commitment: commitment,
        });
        let legacy_digest = request.request_digest.clone().unwrap();
        let key = StoredSigningKey::generate();
        let input = DecisionSigningRequest {
            request: &request,
            option_id: "approve",
            text: None,
            user_id: "user-1",
            device_id: "device-1",
        };
        // The legacy top-level digest is not the one the private context renders.
        let error = build_value_decision_signature(&key, input, None, Some(&legacy_digest))
            .expect_err("legacy digest must not satisfy the private context");
        assert_eq!(error.to_string(), REQUEST_CHANGED_ERROR);
        let rendered = asserted_request_digest(&request).unwrap();
        assert_eq!(rendered, request.signing.as_ref().unwrap().request_digest);
        build_value_decision_signature(&key, input, None, Some(rendered))
            .expect("the private context digest signs");
    }

    #[test]
    fn signing_fails_when_request_digest_is_missing() {
        let mut request = request();
        request.request_digest = None;
        let key = StoredSigningKey::generate();
        let error = build_decision_signature(
            &key,
            DecisionSigningRequest {
                request: &request,
                option_id: "approve",
                text: None,
                user_id: "user-1",
                device_id: "device-1",
            },
        )
        .expect_err("missing digest should fail signing");

        assert!(error.to_string().contains("request digest is missing"));
    }

    #[test]
    fn signing_fails_when_option_is_not_available() {
        let request = request();
        let key = StoredSigningKey::generate();
        let error = build_decision_signature(
            &key,
            DecisionSigningRequest {
                request: &request,
                option_id: "reject",
                text: None,
                user_id: "user-1",
                device_id: "device-1",
            },
        )
        .expect_err("unknown option should fail signing");

        assert!(error.to_string().contains("option reject is not available"));
    }

    #[test]
    fn signing_fails_when_request_content_does_not_match_digest() {
        let mut request = request();
        request.title = "Tampered after the digest was computed".to_string();
        let key = StoredSigningKey::generate();
        let error = build_decision_signature(
            &key,
            DecisionSigningRequest {
                request: &request,
                option_id: "approve",
                text: None,
                user_id: "user-1",
                device_id: "device-1",
            },
        )
        .expect_err("a stale digest must fail signing");

        assert!(error.to_string().contains("does not match request content"));
    }

    #[test]
    fn private_signing_rejects_tampered_content_and_unknown_versions() {
        let mut request = request();
        let commitment =
            nod_proto::recipients_commitment(&request.recipients, "test-salt").unwrap();
        request.signing = Some(nod_proto::RequestSigningContext {
            version: nod_proto::REQUEST_DIGEST_VERSION.to_string(),
            request_digest: nod_proto::request_digest_v1(&request, &commitment).unwrap(),
            recipients_commitment: commitment,
        });
        let key = StoredSigningKey::generate();
        request.title.push_str(" forged");
        let sign = |request: &Request| {
            build_decision_signature(
                &key,
                DecisionSigningRequest {
                    request,
                    option_id: "approve",
                    text: None,
                    user_id: "owner",
                    device_id: "device",
                },
            )
        };
        assert!(sign(&request)
            .unwrap_err()
            .to_string()
            .contains("does not match request content"));
        request.signing.as_mut().unwrap().version = "nod-request-v999".to_string();
        assert!(sign(&request)
            .unwrap_err()
            .to_string()
            .contains("unsupported request signing version"));
    }

    #[test]
    fn legacy_tagged_ordinary_and_value_cards_still_sign() {
        let key = StoredSigningKey::generate();
        let commitment = |request: &Request, salt: &str| {
            nod_proto::recipients_commitment(&request.recipients, salt).unwrap()
        };

        // Ordinary card issued under the pre-collapse nod-request-v2 tag.
        let mut ordinary = request();
        ordinary.request_digest = None;
        let ordinary_commitment = commitment(&ordinary, "legacy-ordinary-salt");
        let legacy_ordinary =
            nod_proto::request_digest_legacy_structured_v2(&ordinary, &ordinary_commitment)
                .unwrap();
        ordinary.signing = Some(nod_proto::RequestSigningContext {
            version: nod_proto::LEGACY_STRUCTURED_REQUEST_DIGEST_VERSION.into(),
            recipients_commitment: ordinary_commitment,
            request_digest: legacy_ordinary.clone(),
        });
        let signature = build_decision_signature(
            &key,
            DecisionSigningRequest {
                request: &ordinary,
                option_id: "approve",
                text: None,
                user_id: "owner",
                device_id: "device",
            },
        )
        .expect("legacy ordinary tag must still sign");
        assert_eq!(signature.request_digest, legacy_ordinary);
        assert_eq!(signature.payload_version, None);

        // Value card issued under the pre-collapse nod-request-v3 tag.
        let mut value = ordinary.clone();
        let field = nod_proto::AnswerField::Number {
            label: "Count".into(),
            default: nod_proto::AnswerValue::Number {
                decimal: "4".into(),
            },
        };
        value.answer_field = Some(field.clone());
        let value_commitment = commitment(&value, "legacy-value-salt");
        let legacy_value = nod_proto::value_signing::value_request_digest_legacy_v3(
            &value,
            &value_commitment,
            &field,
        )
        .unwrap();
        value.signing = Some(nod_proto::RequestSigningContext {
            version: nod_proto::value_signing::LEGACY_VALUE_REQUEST_DIGEST_VERSION.into(),
            recipients_commitment: value_commitment,
            request_digest: legacy_value.clone(),
        });
        let answer = nod_proto::AnswerValue::Number {
            decimal: "7".into(),
        };
        let signature = build_value_decision_signature(
            &key,
            DecisionSigningRequest {
                request: &value,
                option_id: "approve",
                text: None,
                user_id: "owner",
                device_id: "device",
            },
            Some(&answer),
            Some(&legacy_value),
        )
        .expect("legacy value tag must still sign");
        assert_eq!(signature.request_digest, legacy_value);
        assert_eq!(
            signature.payload_version.as_deref(),
            Some(nod_proto::value_signing::VALUE_DECISION_PAYLOAD_VERSION)
        );
    }

    #[test]
    fn generated_public_key_is_the_composite_the_server_enrolls() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

        let key = StoredSigningKey::generate();
        let public_key = key
            .device_signing_key()
            .expect("generated key should expose a public key");
        let bytes = URL_SAFE_NO_PAD
            .decode(public_key.public_key)
            .expect("public key should be base64url encoded");

        assert_eq!(bytes.len(), nod_proto::COMPOSITE_PUBLIC_KEY_LENGTH);
        assert_eq!(bytes[0], nod_proto::COMPOSITE_VERSION);
    }

    /// A `ForeignSigner` (the Secure Enclave seam) must drive the exact same
    /// canonical path: `build_decision_signature` builds the bytes, hands them to
    /// the backend, and the resulting signature verifies against the backend's
    /// public key over those exact bytes. Emulates the SE with a software key so
    /// the test can assert real signature verification.
    #[test]
    fn foreign_signer_path_produces_verifiable_signature() {
        use std::sync::{Arc, Mutex};

        struct FakeSecureEnclave {
            key: StoredSigningKey,
            signed_payload: Arc<Mutex<Option<Vec<u8>>>>,
        }

        impl ForeignSigner for FakeSecureEnclave {
            fn provision(&self, _profile_id: &str) -> Result<ForeignSignerKey> {
                self.signing_key(_profile_id).map(|k| k.unwrap())
            }
            fn signing_key(&self, _profile_id: &str) -> Result<Option<ForeignSignerKey>> {
                Ok(Some(ForeignSignerKey {
                    key_id: self.key.key_id(),
                    public_key: self.key.public_key()?,
                }))
            }
            fn sign(&self, _profile_id: &str, payload: &[u8]) -> Result<String> {
                // Capture the exact bytes the runtime asked the hardware to sign.
                *self.signed_payload.lock().unwrap() = Some(payload.to_vec());
                self.key.sign(payload)
            }
            fn remove(&self, _profile_id: &str) -> Result<()> {
                Ok(())
            }
        }

        let software = StoredSigningKey::generate();
        let public_key = software.public_key().unwrap();
        let signed_payload = Arc::new(Mutex::new(None));
        let backend: Arc<dyn ForeignSigner> = Arc::new(FakeSecureEnclave {
            key: software,
            signed_payload: signed_payload.clone(),
        });

        let key = backend.signing_key("p1").unwrap().unwrap();
        let signer = ForeignDeviceSigner {
            backend: backend.clone(),
            profile_id: "p1".to_string(),
            key,
        };

        let request = request();
        let signature = build_decision_signature(
            &signer,
            DecisionSigningRequest {
                request: &request,
                option_id: "approve",
                text: None,
                user_id: "user-1",
                device_id: "device-1",
            },
        )
        .expect("foreign signer should produce a signature");

        assert_eq!(signature.key_id, signer.key_id());
        assert_eq!(signature.algorithm, DECISION_SIGNING_ALGORITHM);
        let payload = signed_payload
            .lock()
            .unwrap()
            .clone()
            .expect("backend was asked to sign");
        nod_proto::verify_payload(&public_key, &payload, &signature.signature)
            .expect("the foreign signature must verify against the backend public key");
    }
}
