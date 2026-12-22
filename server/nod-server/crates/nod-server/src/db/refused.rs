//! Cards the server turned away. They are not cards: nothing here is ever sent
//! to a device or can be answered. They exist so the owner can see which script
//! is failing and why.

use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};

use super::now_string;
use crate::{auth, error::ApiError};

pub struct RefusedCard<'a> {
    pub token: Option<&'a str>,
    pub title: Option<&'a str>,
    pub channel_id: Option<&'a str>,
    pub status: u16,
    pub message: &'a str,
}

/// Repeats of the same refusal share one row. A token the server has never seen
/// leaves no text of its own, so a stranger can add at most a handful of rows.
pub async fn record_refused_card(pool: &SqlitePool, card: RefusedCard<'_>) -> Result<(), ApiError> {
    let sender = match card.token {
        Some(token) => {
            sqlx::query("SELECT id, channel_id, revoked_at FROM issuer_tokens WHERE token_hash = ?")
                .bind(auth::hash_secret(token))
                .fetch_optional(pool)
                .await?
        }
        None => None,
    };
    let sender_id: Option<String> = sender.as_ref().map(|row| row.get("id"));
    // Only a missing or unknown token is worth a row of its own.
    if sender_id.is_none() && card.status != 401 {
        return Ok(());
    }
    let removed = sender
        .as_ref()
        .is_some_and(|row| row.get::<Option<String>, _>("revoked_at").is_some());
    let bound: Option<String> = sender.as_ref().and_then(|row| row.get("channel_id"));
    let channel = bound
        .as_deref()
        .or(card.channel_id.filter(|_| sender_id.is_some()));
    let channel_exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM channels WHERE id = ?)")
            .bind(channel)
            .fetch_one(pool)
            .await?;
    let title = card.title.filter(|_| sender_id.is_some());
    let reason = match (card.status, &sender_id) {
        (401, None) => "Nod doesn't know the token it used.".to_string(),
        (401, Some(_)) if removed => "This sender was removed.".to_string(),
        (403, _) => format!(
            "Its token can't send to {}.",
            channel.unwrap_or("that channel")
        ),
        (404, _) if !channel_exists => {
            format!("There is no channel {}.", channel.unwrap_or("by that name"))
        }
        (404, _) => "It was addressed to someone Nod doesn't know.".to_string(),
        _ if card.message.contains("expires_at is already in the past") => {
            "Its deadline had already passed.".to_string()
        }
        _ => {
            let text = card.message.trim_start_matches("bad request: ");
            format!("Nod couldn't accept it: {text}.")
        }
    };
    let clip = |text: &str, max: usize| text.chars().take(max).collect::<String>();
    let (title, channel) = (title.map(|t| clip(t, 200)), channel.map(|c| clip(c, 100)));
    let (reason, error) = (
        clip(&reason, 400),
        clip(&format!("{} {}", card.status, card.message), 400),
    );
    let same = hex::encode(Sha256::digest(serde_json::to_vec(&(
        &sender_id, &channel, &title, &reason,
    ))?));
    let now = now_string();
    sqlx::query(
        "INSERT INTO refused_cards (id, same, issuer_token_id, channel_id, title, reason, error, times, first_at, last_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, ?)
         ON CONFLICT(same) DO UPDATE SET times = times + 1, last_at = excluded.last_at, error = excluded.error",
    )
    .bind(auth::new_id())
    .bind(same)
    .bind(sender_id)
    .bind(channel)
    .bind(title)
    .bind(reason)
    .bind(error)
    .bind(&now)
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn prune_refused(pool: &SqlitePool, retention_days: i64) -> Result<(), ApiError> {
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(retention_days.max(1)))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    sqlx::query("DELETE FROM refused_cards WHERE last_at < ?")
        .bind(cutoff)
        .execute(pool)
        .await?;
    Ok(())
}
