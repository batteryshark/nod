//! The card as one string: the server writes it once and stores it, a device
//! signs a digest of exactly the characters it received, and nobody re-encodes
//! anything. What the device shows is parsed from that same string.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{request::Request, signing::SigningError};

/// Prefixes the text before it is hashed, so the digest can stand for nothing else.
pub const CARD_VERSION: &str = "nod-card-v1";

/// Write a new card's text. Only the server does this, once per card.
pub fn card_text(request: &Request, commitment: &str) -> Result<String, SigningError> {
    Ok(serde_json::to_string(&content(request, commitment))?)
}

/// What a device signs as `request_digest` after reading `text`.
pub fn card_digest(text: &str) -> String {
    hex::encode(Sha256::digest(format!("{CARD_VERSION}\n{text}")))
}

/// Whether the readable fields say the same as the signed text. A caller that
/// reads the fields needs this: a signature covers the text alone.
pub fn card_matches(request: &Request, text: &str) -> bool {
    let Ok(card) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    let commitment = request
        .signing
        .as_ref()
        .map_or("", |signing| signing.recipients_commitment.as_str());
    card == content(request, commitment)
}

fn content(request: &Request, commitment: &str) -> Value {
    let time =
        |at: chrono::DateTime<chrono::Utc>| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut card = json!({
        "id": request.id,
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
        "expires_at": request.expires_at.map(time),
        "created_at": time(request.created_at),
        "options": request.options,
    });
    if let Some(field) = &request.answer_field {
        card["answer_field"] = json!(field);
    }
    if let Some(url) = &request.callback_url {
        card["callback_url"] = json!(url);
    }
    card
}
