use sqlx::{Row, SqlitePool};

use super::{
    get_channel, now_string,
    validation::{parse_optional_time, parse_time},
};
use crate::{
    auth::{generate_token, hash_secret, new_id},
    error::ApiError,
    models::{AdminIssuerToken, CreateIssuerTokenRequest, NewIssuerTokenResponse},
};

pub async fn list_issuer_tokens_for_admin(
    pool: &SqlitePool,
) -> Result<Vec<AdminIssuerToken>, ApiError> {
    let rows = sqlx::query(
        r#"
        SELECT id, name, channel_id, scopes_json, created_at, revoked_at
        FROM issuer_tokens
        ORDER BY created_at DESC
        "#,
    )
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            let scopes_json: String = row.get("scopes_json");
            Ok(AdminIssuerToken {
                id: row.get("id"),
                name: row.get("name"),
                channel_id: row.get("channel_id"),
                scopes: serde_json::from_str(&scopes_json)?,
                created_at: parse_time(row.get("created_at"))?,
                revoked_at: parse_optional_time(row.get("revoked_at"))?,
            })
        })
        .collect()
}

pub async fn revoke_issuer_token(pool: &SqlitePool, token_id: &str) -> Result<(), ApiError> {
    let decision = sqlx::query(
        r#"
        UPDATE issuer_tokens
        SET revoked_at = ?
        WHERE id = ? AND revoked_at IS NULL
        "#,
    )
    .bind(now_string())
    .bind(token_id)
    .execute(pool)
    .await?;
    if decision.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(())
}

pub async fn create_issuer_token(
    pool: &SqlitePool,
    req: CreateIssuerTokenRequest,
) -> Result<NewIssuerTokenResponse, ApiError> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(ApiError::BadRequest(
            "name must be 1 to 100 characters".to_string(),
        ));
    }
    get_channel(pool, &req.channel_id).await?;
    let token = generate_token("nod_issuer");
    let id = new_id();
    sqlx::query(
        "INSERT INTO issuer_tokens (id, name, token_hash, channel_id, scopes_json, created_at) VALUES (?, ?, ?, ?, '[]', ?)",
    )
    .bind(&id)
    .bind(name)
    .bind(hash_secret(&token))
    .bind(&req.channel_id)
    .bind(now_string())
    .execute(pool)
    .await?;
    Ok(NewIssuerTokenResponse {
        id,
        name: name.to_string(),
        channel_id: Some(req.channel_id),
        token,
    })
}

/// The script keeps its token; its next card lands in the new channel.
pub async fn move_issuer_token(
    pool: &SqlitePool,
    token_id: &str,
    channel_id: &str,
) -> Result<(), ApiError> {
    get_channel(pool, channel_id).await?;
    let moved =
        sqlx::query("UPDATE issuer_tokens SET channel_id = ? WHERE id = ? AND revoked_at IS NULL")
            .bind(channel_id)
            .bind(token_id)
            .execute(pool)
            .await?;
    found(moved.rows_affected())
}

/// Same sender, new secret. The old one stops working at once.
pub async fn replace_issuer_token(
    pool: &SqlitePool,
    token_id: &str,
) -> Result<NewIssuerTokenResponse, ApiError> {
    let token = generate_token("nod_issuer");
    let row = sqlx::query(
        "UPDATE issuer_tokens SET token_hash = ? WHERE id = ? AND revoked_at IS NULL RETURNING name, channel_id",
    )
    .bind(hash_secret(&token))
    .bind(token_id)
    .fetch_optional(pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok(NewIssuerTokenResponse {
        id: token_id.to_string(),
        name: row.get("name"),
        channel_id: row.get("channel_id"),
        token,
    })
}

/// Undo a removal. The same token works again.
pub async fn restore_issuer_token(pool: &SqlitePool, token_id: &str) -> Result<(), ApiError> {
    let restored = sqlx::query(
        "UPDATE issuer_tokens SET revoked_at = NULL WHERE id = ? AND revoked_at IS NOT NULL
         AND (channel_id IS NULL OR channel_id IN (SELECT id FROM channels))",
    )
    .bind(token_id)
    .execute(pool)
    .await?;
    found(restored.rows_affected())
}

fn found(rows: u64) -> Result<(), ApiError> {
    if rows == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(())
}
