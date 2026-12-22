//! Touch ID for the admin page: WebAuthn with ES256 keys and user verification.
//!
//! An admin session can add a device, and a device can approve. So a session
//! alone is not enough once a passkey exists: adding a device needs a fresh
//! touch. Software driving a signed-in browser cannot supply one. The admin
//! token is the backup for both.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::http::HeaderMap;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use p256::{
    ecdsa::{signature::Verifier, Signature, VerifyingKey},
    pkcs8::DecodePublicKey,
};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};

use crate::{auth, db::now_string, error::ApiError, state::AppState};

const CHALLENGE_LIFETIME: Duration = Duration::from_secs(180);
const MAX_CHALLENGES: usize = 64;
const USER_PRESENT_AND_VERIFIED: u8 = 0b101;

/// What a touch is for. A touch given for one purpose is useless for another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Purpose {
    SignIn,
    AddDevice,
    ChangePasskeys,
    Register,
}

#[derive(Clone, Default)]
pub(crate) struct Challenges(Arc<Mutex<HashMap<String, (Purpose, Instant)>>>);

impl Challenges {
    pub fn issue(&self, purpose: Purpose) -> String {
        let mut bytes = [0_u8; 32];
        OsRng.fill_bytes(&mut bytes);
        let challenge = URL_SAFE_NO_PAD.encode(bytes);
        let mut open = self.open();
        open.retain(|_, (_, at)| at.elapsed() < CHALLENGE_LIFETIME);
        if open.len() >= MAX_CHALLENGES {
            open.clear();
        }
        open.insert(challenge.clone(), (purpose, Instant::now()));
        challenge
    }

    /// Each challenge works once.
    fn take(&self, challenge: &str, purpose: Purpose) -> bool {
        self.open()
            .remove(challenge)
            .is_some_and(|(issued_for, at)| {
                issued_for == purpose && at.elapsed() < CHALLENGE_LIFETIME
            })
    }

    fn open(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Purpose, Instant)>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Passkey {
    id: String,
    name: String,
    created_at: String,
    last_used_at: Option<String>,
}

pub(crate) async fn list(pool: &SqlitePool) -> Result<Vec<Passkey>, ApiError> {
    let rows =
        sqlx::query("SELECT id, name, created_at, last_used_at FROM passkeys ORDER BY created_at")
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .map(|row| Passkey {
            id: row.get("id"),
            name: row.get("name"),
            created_at: row.get("created_at"),
            last_used_at: row.get("last_used_at"),
        })
        .collect())
}

pub(crate) async fn ids(pool: &SqlitePool) -> Result<Vec<String>, ApiError> {
    Ok(sqlx::query_scalar("SELECT id FROM passkeys")
        .fetch_all(pool)
        .await?)
}

/// The browser's answer to a touch. Every field is base64url.
#[derive(Debug, Deserialize)]
pub(crate) struct Assertion {
    id: String,
    client_data: String,
    authenticator_data: String,
    signature: String,
}

pub(crate) async fn verify(
    state: &AppState,
    assertion: &Assertion,
    purpose: Purpose,
) -> Result<(), ApiError> {
    let row = sqlx::query("SELECT public_key, origin, sign_count FROM passkeys WHERE id = ?")
        .bind(&assertion.id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or(ApiError::Forbidden)?;
    let client_data = decode(&assertion.client_data)?;
    let authenticator_data = decode(&assertion.authenticator_data)?;
    let origin = check_client_data(state, &client_data, "webauthn.get", purpose)?;
    if origin != row.get::<String, _>("origin") {
        return Err(ApiError::Forbidden);
    }
    let count = check_authenticator_data(&authenticator_data, &origin)?;
    let key = VerifyingKey::from_sec1_bytes(&decode(row.get("public_key"))?)
        .map_err(|_| ApiError::Forbidden)?;
    let signature =
        Signature::from_der(&decode(&assertion.signature)?).map_err(|_| ApiError::Forbidden)?;
    let mut signed = authenticator_data;
    signed.extend_from_slice(&Sha256::digest(&client_data));
    key.verify(&signed, &signature)
        .map_err(|_| ApiError::Forbidden)?;
    // Apple's synced passkeys always report 0; a counter that exists must rise.
    if count != 0 && i64::from(count) <= row.get::<i64, _>("sign_count") {
        return Err(ApiError::Forbidden);
    }
    sqlx::query("UPDATE passkeys SET sign_count = ?, last_used_at = ? WHERE id = ?")
        .bind(i64::from(count))
        .bind(now_string())
        .bind(&assertion.id)
        .execute(&state.pool)
        .await?;
    Ok(())
}

/// `public_key` is the SubjectPublicKeyInfo from the browser's `getPublicKey()`.
#[derive(Debug, Deserialize)]
pub(crate) struct Registration {
    id: String,
    name: String,
    public_key: String,
    client_data: String,
    authenticator_data: String,
}

/// No attestation is checked: the caller has already proven they are the admin,
/// so the key they hand over is by definition one they chose.
pub(crate) async fn register(
    state: &AppState,
    registration: &Registration,
) -> Result<(), ApiError> {
    let client_data = decode(&registration.client_data)?;
    let origin = check_client_data(state, &client_data, "webauthn.create", Purpose::Register)?;
    check_authenticator_data(&decode(&registration.authenticator_data)?, &origin)?;
    let key = VerifyingKey::from_public_key_der(&decode(&registration.public_key)?)
        .map_err(|_| ApiError::BadRequest("only ES256 passkeys are supported".to_string()))?;
    let name: String = registration.name.trim().chars().take(80).collect();
    if registration.id.is_empty() || registration.id.len() > 1400 || name.is_empty() {
        return Err(ApiError::BadRequest("invalid passkey".to_string()));
    }
    sqlx::query(
        "INSERT INTO passkeys (id, name, public_key, origin, created_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&registration.id)
    .bind(name)
    .bind(URL_SAFE_NO_PAD.encode(key.to_encoded_point(false).as_bytes()))
    .bind(origin)
    .bind(now_string())
    .execute(&state.pool)
    .await?;
    Ok(())
}

pub(crate) async fn remove(pool: &SqlitePool, id: &str) -> Result<(), ApiError> {
    let removed = sqlx::query("DELETE FROM passkeys WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    if removed.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(())
}

/// Proof that the person is here now, not just that a session is open.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Proof {
    #[serde(default)]
    passkey: Option<Assertion>,
    #[serde(default)]
    token: Option<String>,
}

pub(crate) async fn require_presence(
    state: &AppState,
    headers: &HeaderMap,
    proof: &Proof,
    purpose: Purpose,
) -> Result<(), ApiError> {
    auth::require_admin(headers, state.config.admin_token()).await?;
    // Scripts send the admin token itself with every call.
    if headers.contains_key(axum::http::header::AUTHORIZATION) {
        return Ok(());
    }
    if let Some(token) = &proof.token {
        return auth::check_admin_token(token, state.config.admin_token()).await;
    }
    if let Some(assertion) = &proof.passkey {
        return verify(state, assertion, purpose).await;
    }
    if purpose == Purpose::AddDevice && ids(&state.pool).await?.is_empty() {
        return Ok(());
    }
    Err(ApiError::ConfirmationRequired)
}

fn decode(value: &str) -> Result<Vec<u8>, ApiError> {
    URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| ApiError::BadRequest("passkey fields must be base64url".to_string()))
}

/// Returns the page origin the browser vouches for.
fn check_client_data(
    state: &AppState,
    raw: &[u8],
    kind: &str,
    purpose: Purpose,
) -> Result<String, ApiError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ClientData {
        #[serde(rename = "type")]
        kind: String,
        challenge: String,
        origin: String,
        #[serde(default)]
        cross_origin: bool,
    }
    let data: ClientData = serde_json::from_slice(raw)?;
    if data.kind != kind || data.cross_origin || !state.challenges.take(&data.challenge, purpose) {
        return Err(ApiError::Forbidden);
    }
    Ok(data.origin)
}

/// Returns the signature counter.
fn check_authenticator_data(data: &[u8], origin: &str) -> Result<u32, ApiError> {
    let host = url::Url::parse(origin)
        .ok()
        .and_then(|url| url.host_str().map(ToOwned::to_owned))
        .ok_or(ApiError::Forbidden)?;
    if data.len() < 37
        || data[..32] != Sha256::digest(host.as_bytes())[..]
        || data[32] & USER_PRESENT_AND_VERIFIED != USER_PRESENT_AND_VERIFIED
    {
        return Err(ApiError::Forbidden);
    }
    Ok(u32::from_be_bytes([data[33], data[34], data[35], data[36]]))
}
