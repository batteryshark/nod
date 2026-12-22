use axum::http::HeaderMap;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::Utc;
use rand::{rngs::OsRng, Rng, RngCore};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use crate::{
    error::ApiError,
    models::{Device, DevicePlatform, IssuerToken},
};

#[derive(Debug, Clone)]
pub enum Principal {
    Admin,
    Device(Box<Device>),
    Issuer(IssuerToken),
}

pub const ADMIN_SESSION_COOKIE: &str = "nod_admin_session";
const ADMIN_SESSION_SECONDS: i64 = 12 * 60 * 60;

pub fn hash_secret(secret: &str) -> String {
    let digest = Sha256::digest(secret.as_bytes());
    hex::encode(digest)
}

pub fn generate_token(prefix: &str) -> String {
    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    format!("{prefix}_{}", URL_SAFE_NO_PAD.encode(bytes))
}

/// Symbols an enrollment code is drawn from: uppercase alphanumerics, sampled
/// uniformly (≈41 bits for 8 characters). Uppercasing a mixed-case sample
/// would double the weight of letters versus digits.
pub const ENROLLMENT_CODE_ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
pub const ENROLLMENT_CODE_LENGTH: usize = 8;

pub fn generate_enrollment_code() -> String {
    let mut rng = OsRng;
    (0..ENROLLMENT_CODE_LENGTH)
        .map(|_| {
            let index = rng.gen_range(0..ENROLLMENT_CODE_ALPHABET.len());
            ENROLLMENT_CODE_ALPHABET[index] as char
        })
        .collect()
}

pub fn bearer_token(headers: &HeaderMap) -> Result<&str, ApiError> {
    let value = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .ok_or(ApiError::Unauthorized)?;
    value.strip_prefix("Bearer ").ok_or(ApiError::Unauthorized)
}

pub fn admin_token_matches(token: &str, admin_token: &str) -> bool {
    constant_time_eq(token.as_bytes(), admin_token.as_bytes())
}

/// Flat delay on a wrong token so guessing it is slow, without any per-IP state.
const WRONG_TOKEN_DELAY: std::time::Duration = std::time::Duration::from_millis(500);

pub async fn check_admin_token(token: &str, admin_token: &str) -> Result<(), ApiError> {
    if admin_token_matches(token.trim(), admin_token) {
        return Ok(());
    }
    tokio::time::sleep(WRONG_TOKEN_DELAY).await;
    Err(ApiError::Forbidden)
}

/// `secure` adds the `Secure` attribute. It is set when the login arrived over
/// TLS (directly or via `X-Forwarded-Proto: https`); plain-HTTP LAN installs
/// would otherwise never see the cookie again.
pub fn create_admin_session_cookie(admin_token: &str, secure: bool) -> String {
    let expires_at = Utc::now().timestamp() + ADMIN_SESSION_SECONDS;
    let value = admin_session_value(expires_at, admin_token);
    let secure = if secure { "; Secure" } else { "" };
    format!(
        "{ADMIN_SESSION_COOKIE}={value}; Path=/; Max-Age={ADMIN_SESSION_SECONDS}; HttpOnly; SameSite=Lax{secure}"
    )
}

/// Whether the request reached us over TLS: either the URI itself is `https`
/// (rare behind axum) or a terminating proxy said so in `X-Forwarded-Proto`.
pub fn request_over_tls(headers: &HeaderMap, uri: &axum::http::Uri) -> bool {
    if uri.scheme_str() == Some("https") {
        return true;
    }
    headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .is_some_and(|proto| proto.eq_ignore_ascii_case("https"))
}

pub fn expired_admin_session_cookie() -> String {
    format!("{ADMIN_SESSION_COOKIE}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax")
}

pub fn valid_admin_session(headers: &HeaderMap, admin_token: &str) -> bool {
    let Some(value) = cookie_value(headers, ADMIN_SESSION_COOKIE) else {
        return false;
    };
    let Some((expires_at, signature)) = value.split_once('.') else {
        return false;
    };
    let Ok(expires_at) = expires_at.parse::<i64>() else {
        return false;
    };
    if expires_at <= Utc::now().timestamp() {
        return false;
    }

    let expected = admin_session_signature(expires_at, admin_token);
    constant_time_eq(signature.as_bytes(), expected.as_bytes())
}

pub async fn require_admin(headers: &HeaderMap, admin_token: &str) -> Result<(), ApiError> {
    if let Some(value) = headers.get(axum::http::header::AUTHORIZATION) {
        let token = value
            .to_str()
            .ok()
            .and_then(|value| value.strip_prefix("Bearer "))
            .ok_or(ApiError::Unauthorized)?;
        if admin_token_matches(token, admin_token) {
            return Ok(());
        }
        return Err(ApiError::Forbidden);
    }

    if valid_admin_session(headers, admin_token) {
        return Ok(());
    }

    Err(ApiError::Unauthorized)
}

pub async fn authenticate(
    headers: &HeaderMap,
    pool: &SqlitePool,
    admin_token: &str,
) -> Result<Principal, ApiError> {
    let token = bearer_token(headers)?;
    if admin_token_matches(token, admin_token) {
        return Ok(Principal::Admin);
    }

    let hash = hash_secret(token);
    if let Some(device) = find_device_by_hash(pool, &hash).await? {
        touch_device(pool, &device).await?;
        return Ok(Principal::Device(Box::new(device)));
    }

    if let Some(issuer) = find_issuer_token_by_hash(pool, &hash).await? {
        return Ok(Principal::Issuer(issuer));
    }

    Err(ApiError::Unauthorized)
}

pub async fn require_device(headers: &HeaderMap, pool: &SqlitePool) -> Result<Device, ApiError> {
    let token = bearer_token(headers)?;
    let hash = hash_secret(token);
    let device = find_device_by_hash(pool, &hash)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    touch_device(pool, &device).await?;
    Ok(device)
}

pub fn require_request_write(principal: &Principal, channel_id: &str) -> Result<(), ApiError> {
    match principal {
        Principal::Admin => Ok(()),
        Principal::Issuer(token) if token_reaches(token, "write", channel_id) => Ok(()),
        _ => Err(ApiError::Forbidden),
    }
}

pub fn require_request_read(principal: &Principal, channel_id: &str) -> Result<(), ApiError> {
    match principal {
        Principal::Admin => Ok(()),
        Principal::Issuer(token) if token_reaches(token, "read", channel_id) => Ok(()),
        Principal::Device(_) => Ok(()),
        _ => Err(ApiError::Forbidden),
    }
}

pub fn require_request_cancel(principal: &Principal, channel_id: &str) -> Result<(), ApiError> {
    match principal {
        Principal::Admin => Ok(()),
        Principal::Issuer(token) if token_reaches(token, "cancel", channel_id) => Ok(()),
        _ => Err(ApiError::Forbidden),
    }
}

/// A token belongs to one channel and may send to it and read it. One from
/// before that rule has no channel yet and keeps the scopes it was made with.
fn token_reaches(token: &IssuerToken, operation: &str, channel_id: &str) -> bool {
    if let Some(own) = &token.channel_id {
        return own == channel_id;
    }
    let channel_scope = format!("requests:{operation}:{channel_id}");
    let any_channel_scope = format!("requests:*:{channel_id}");
    token.scopes.iter().any(|scope| {
        scope == "*"
            || scope == "requests:*"
            || scope == &format!("requests:{operation}")
            || scope == &channel_scope
            || scope == &any_channel_scope
            || (operation == "read"
                && (scope == "requests:write" || scope == &format!("requests:write:{channel_id}")))
    })
}

pub async fn find_device_by_hash(
    pool: &SqlitePool,
    hash: &str,
) -> Result<Option<Device>, ApiError> {
    let row = sqlx::query(
        r#"
        SELECT id, COALESCE(user_id, 'owner') AS user_id, name, platform, native_app_id,
            push_provider, push_token, signing_key_id, signing_key_algorithm, signing_public_key,
            notification_sound, notification_preferences_json, last_seen_at, created_at
        FROM devices
        WHERE token_hash = ? AND revoked_at IS NULL
        "#,
    )
    .bind(hash)
    .fetch_optional(pool)
    .await?;

    row.map(|row| {
        Ok(Device {
            id: row.get("id"),
            user_id: row.get("user_id"),
            name: row.get("name"),
            platform: DevicePlatform::from(row.get::<String, _>("platform").as_str()),
            native_app_id: row.get("native_app_id"),
            push_provider: row.get("push_provider"),
            push_token: row.get("push_token"),
            signing_key_id: row.get("signing_key_id"),
            signing_key_algorithm: row.get("signing_key_algorithm"),
            signing_public_key: row.get("signing_public_key"),
            notification_sound: row.get("notification_sound"),
            notification_preferences: serde_json::from_str(
                &row.get::<String, _>("notification_preferences_json"),
            )?,
            last_seen_at: parse_time(row.get("last_seen_at"))?,
            created_at: parse_time(row.get("created_at"))?,
        })
    })
    .transpose()
}

pub async fn find_issuer_token_by_hash(
    pool: &SqlitePool,
    hash: &str,
) -> Result<Option<IssuerToken>, ApiError> {
    let row = sqlx::query(
        r#"
        SELECT id, channel_id, scopes_json, revoked_at, last_used_at
        FROM issuer_tokens
        WHERE token_hash = ?
        "#,
    )
    .bind(hash)
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let id: String = row.get("id");
    touch_issuer_token(pool, &id, row.get("last_used_at")).await?;
    if row.get::<Option<String>, _>("revoked_at").is_some() {
        return Ok(None);
    }
    Ok(Some(IssuerToken {
        id,
        channel_id: row.get("channel_id"),
        scopes: serde_json::from_str(row.get("scopes_json"))?,
    }))
}

/// Also for a removed token: the admin page shows which ones still try.
async fn touch_issuer_token(
    pool: &SqlitePool,
    id: &str,
    last_used_at: Option<String>,
) -> Result<(), ApiError> {
    let recent = (Utc::now() - chrono::Duration::seconds(60))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    if last_used_at.is_some_and(|at| at > recent) {
        return Ok(());
    }
    sqlx::query("UPDATE issuer_tokens SET last_used_at = ? WHERE id = ?")
        .bind(crate::db::now_string())
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

async fn touch_device(pool: &SqlitePool, device: &Device) -> Result<(), ApiError> {
    let cutoff = Utc::now() - chrono::Duration::seconds(30);
    // Even an UPDATE that matches no rows competes for SQLite's writer lock.
    if device.last_seen_at.timestamp_millis() >= cutoff.timestamp_millis() {
        return Ok(());
    }
    sqlx::query("UPDATE devices SET last_seen_at = ? WHERE id = ? AND last_seen_at < ? AND revoked_at IS NULL")
        .bind(crate::db::now_string())
        .bind(&device.id)
        .bind(cutoff.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .execute(pool)
        .await?;
    Ok(())
}

fn parse_time(value: String) -> Result<chrono::DateTime<chrono::Utc>, ApiError> {
    chrono::DateTime::parse_from_rfc3339(&value)
        .map(|dt| dt.with_timezone(&chrono::Utc))
        .map_err(|err| ApiError::Internal(format!("invalid timestamp in database: {err}")))
}

pub fn new_id() -> String {
    Uuid::now_v7().to_string()
}

fn admin_session_value(expires_at: i64, admin_token: &str) -> String {
    format!(
        "{expires_at}.{}",
        admin_session_signature(expires_at, admin_token)
    )
}

fn admin_session_signature(expires_at: i64, admin_token: &str) -> String {
    hash_secret(&format!("nod-admin-session:v1:{expires_at}:{admin_token}"))
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(axum::http::header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='))
        .find_map(|(cookie_name, cookie_value)| {
            (cookie_name == name).then(|| cookie_value.to_string())
        })
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut diff = left.len() ^ right.len();
    let max_len = left.len().max(right.len());
    for index in 0..max_len {
        let left_byte = left.get(index).copied().unwrap_or_default();
        let right_byte = right.get(index).copied().unwrap_or_default();
        diff |= usize::from(left_byte ^ right_byte);
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enrollment_codes_use_the_uppercase_alphanumeric_alphabet() {
        for _ in 0..256 {
            let code = generate_enrollment_code();
            assert_eq!(code.len(), ENROLLMENT_CODE_LENGTH);
            assert!(
                code.bytes().all(|b| ENROLLMENT_CODE_ALPHABET.contains(&b)),
                "{code}"
            );
        }
        assert_eq!(ENROLLMENT_CODE_ALPHABET.len(), 36);
    }

    #[test]
    fn request_over_tls_reads_forwarded_proto_or_scheme() {
        let mut headers = HeaderMap::new();
        let plain: axum::http::Uri = "/admin/session".parse().unwrap();
        assert!(!request_over_tls(&headers, &plain));
        headers.insert("x-forwarded-proto", "https".parse().unwrap());
        assert!(request_over_tls(&headers, &plain));
        headers.insert("x-forwarded-proto", "http, https".parse().unwrap());
        assert!(!request_over_tls(&headers, &plain));
        headers.clear();
        let https: axum::http::Uri = "https://nod.example/admin/session".parse().unwrap();
        assert!(request_over_tls(&headers, &https));
        assert!(create_admin_session_cookie("t", true).ends_with("; Secure"));
        assert!(!create_admin_session_cookie("t", false).contains("Secure"));
    }
}
