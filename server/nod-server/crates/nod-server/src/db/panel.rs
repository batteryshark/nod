//! What the admin page shows: the setup, and one list of cards.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};

use super::push_deliveries::NOT_REGISTERED;
use crate::error::ApiError;

const PAGE: usize = 60;

/// An alert that should have reached a device and did not. `?1` is 1 when the
/// server can push at all; without push, a device not signed up is expected.
/// Three tries (`MISSED_AFTER`) without luck count too, though Nod keeps trying.
const MISSED: &str = "(p.status = 'failed' OR (p.status IN ('queued', 'sending') AND p.attempts >= 3) OR (?1 = 1 AND p.status = 'skipped' AND p.error = ?2))";

#[derive(Serialize)]
pub struct PanelChannel {
    id: String,
    name: String,
    emoji: String,
    cards: i64,
    /// Who gets its cards, and who is in it but turned it off.
    members: Vec<String>,
    off: Vec<String>,
}

#[derive(Serialize)]
pub struct PanelPerson {
    id: String,
    name: String,
    added_at: String,
}

#[derive(Serialize)]
pub struct PanelSender {
    id: String,
    name: String,
    /// Absent for a token from before tokens belonged to one channel.
    channel_id: Option<String>,
    scopes: Option<Vec<String>>,
    cards: i64,
    added_at: String,
    last_card_at: Option<String>,
    last_used_at: Option<String>,
    refused_at: Option<String>,
}

#[derive(Serialize)]
pub struct PanelDevice {
    id: String,
    user_id: String,
    user_name: String,
    name: String,
    platform: String,
    key_fingerprint: Option<String>,
    added_at: String,
    last_seen_at: String,
    /// Set while alerts are not getting through.
    no_alerts: Option<NoAlerts>,
}

#[derive(Serialize)]
pub struct NoAlerts {
    since: Option<String>,
    missed: i64,
    error: String,
}

#[derive(Serialize)]
pub struct PanelRemoved {
    name: String,
    kind: &'static str,
    added_at: String,
    removed_at: String,
    /// Last time a removed sender still tried its token.
    tried_at: Option<String>,
}

#[derive(Serialize)]
pub struct Setup {
    people: Vec<PanelPerson>,
    channels: Vec<PanelChannel>,
    senders: Vec<PanelSender>,
    devices: Vec<PanelDevice>,
    removed: Vec<PanelRemoved>,
    refusals: Vec<Refusal>,
}

/// A sender whose latest card today was turned away.
#[derive(Serialize)]
pub struct Refusal {
    id: String,
    sender_id: Option<String>,
    sender: Option<String>,
    title: Option<String>,
    reason: String,
    times: i64,
    at: String,
}

async fn recent_refusals(pool: &SqlitePool) -> Result<Vec<Refusal>, ApiError> {
    let since = (chrono::Utc::now() - chrono::Duration::hours(24))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let rows = sqlx::query(
        "SELECT f.id, f.issuer_token_id, t.name, f.title, f.reason, f.times, MAX(f.last_at) AS at
         FROM refused_cards f LEFT JOIN issuer_tokens t ON t.id = f.issuer_token_id
         WHERE f.last_at > ? AND f.last_at > COALESCE((SELECT MAX(r.created_at) FROM requests r
            WHERE r.created_by_issuer_token_id = f.issuer_token_id), '')
         GROUP BY f.issuer_token_id ORDER BY at DESC",
    )
    .bind(since)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Refusal {
            id: row.get("id"),
            sender_id: row.get("issuer_token_id"),
            sender: row.get("name"),
            title: row.get("title"),
            reason: row.get("reason"),
            times: row.get("times"),
            at: row.get("at"),
        })
        .collect())
}

pub async fn panel_setup(pool: &SqlitePool, push_enabled: bool) -> Result<Setup, ApiError> {
    let people = sqlx::query(
        "SELECT id, name, created_at FROM users WHERE deleted_at IS NULL ORDER BY name COLLATE NOCASE, id",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|row| PanelPerson {
        id: row.get("id"),
        name: row.get("name"),
        added_at: row.get("created_at"),
    })
    .collect();
    let channels = sqlx::query(
        "SELECT c.id, c.name, c.emoji,
            (SELECT COUNT(*) FROM requests r WHERE r.channel_id = c.id) AS cards,
            (SELECT json_group_array(s.user_id) FROM user_channel_subscriptions s
             JOIN users u ON u.id = s.user_id AND u.deleted_at IS NULL
             WHERE s.channel_id = c.id AND s.subscribed = 1) AS members,
            (SELECT json_group_array(s.user_id) FROM user_channel_subscriptions s
             JOIN users u ON u.id = s.user_id AND u.deleted_at IS NULL
             WHERE s.channel_id = c.id AND s.subscribed = 0) AS off
         FROM channels c ORDER BY c.id != 'default', c.name COLLATE NOCASE",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|row| {
        Ok(PanelChannel {
            id: row.get("id"),
            name: row.get("name"),
            emoji: row.get("emoji"),
            cards: row.get("cards"),
            members: serde_json::from_str(row.get("members"))?,
            off: serde_json::from_str(row.get("off"))?,
        })
    })
    .collect::<Result<_, ApiError>>()?;

    let mut senders = Vec::new();
    let mut removed = Vec::new();
    for row in sqlx::query(
        "SELECT t.id, t.name, t.channel_id, t.scopes_json, t.created_at, t.revoked_at, t.last_used_at,
            (SELECT COUNT(*) FROM requests r WHERE r.created_by_issuer_token_id = t.id) AS cards,
            (SELECT MAX(r.created_at) FROM requests r WHERE r.created_by_issuer_token_id = t.id) AS last_card_at,
            (SELECT MAX(f.last_at) FROM refused_cards f WHERE f.issuer_token_id = t.id) AS refused_at
         FROM issuer_tokens t ORDER BY t.name COLLATE NOCASE, t.created_at",
    )
    .fetch_all(pool)
    .await?
    {
        let revoked_at: Option<String> = row.get("revoked_at");
        let last_used_at: Option<String> = row.get("last_used_at");
        if let Some(removed_at) = revoked_at {
            removed.push(PanelRemoved {
                name: row.get("name"),
                kind: "sender",
                added_at: row.get("created_at"),
                tried_at: last_used_at.filter(|at| *at > removed_at),
                removed_at,
            });
            continue;
        }
        let channel_id: Option<String> = row.get("channel_id");
        senders.push(PanelSender {
            id: row.get("id"),
            name: row.get("name"),
            scopes: match channel_id {
                Some(_) => None,
                None => Some(serde_json::from_str(row.get("scopes_json"))?),
            },
            channel_id,
            cards: row.get("cards"),
            added_at: row.get("created_at"),
            last_card_at: row.get("last_card_at"),
            last_used_at,
            refused_at: row.get("refused_at"),
        });
    }

    let mut devices = Vec::new();
    for row in sqlx::query(
        "SELECT d.id, d.user_id, u.name AS user_name, d.name, d.platform, d.signing_public_key,
            d.push_token, d.created_at, d.last_seen_at, d.revoked_at
         FROM devices d JOIN users u ON u.id = d.user_id ORDER BY d.created_at DESC",
    )
    .fetch_all(pool)
    .await?
    {
        if let Some(removed_at) = row.get("revoked_at") {
            removed.push(PanelRemoved {
                name: row.get("name"),
                kind: "device",
                added_at: row.get("created_at"),
                removed_at,
                tried_at: None,
            });
            continue;
        }
        let no_alerts = no_alerts(pool, &row, push_enabled).await?;
        devices.push(PanelDevice {
            no_alerts,
            id: row.get("id"),
            user_id: row.get("user_id"),
            user_name: row.get("user_name"),
            name: row.get("name"),
            platform: row.get("platform"),
            key_fingerprint: row
                .get::<Option<String>, _>("signing_public_key")
                .map(|key| hex::encode(&Sha256::digest(key.as_bytes())[..8])),
            added_at: row.get("created_at"),
            last_seen_at: row.get("last_seen_at"),
        });
    }
    removed.sort_by(|a, b| b.removed_at.cmp(&a.removed_at));
    Ok(Setup {
        people,
        channels,
        senders,
        devices,
        removed,
        refusals: recent_refusals(pool).await?,
    })
}

async fn no_alerts(
    pool: &SqlitePool,
    device: &SqliteRow,
    push_enabled: bool,
) -> Result<Option<NoAlerts>, ApiError> {
    if !push_enabled || !matches!(device.get("platform"), "ios" | "watchos") {
        return Ok(None);
    }
    let signed_up = device.get::<Option<String>, _>("push_token").is_some();
    let row = sqlx::query(&format!(
        "SELECT MIN(r.created_at) AS since, COUNT(*) AS missed,
            (SELECT error FROM push_deliveries l WHERE l.device_id = ?3 ORDER BY l.updated_at DESC LIMIT 1) AS error
         FROM push_deliveries p JOIN requests r ON r.id = p.request_id
         WHERE p.device_id = ?3 AND {MISSED} AND p.updated_at > COALESCE(
            (SELECT MAX(a.updated_at) FROM push_deliveries a WHERE a.device_id = ?3 AND a.status = 'accepted'), '')"
    ))
    .bind(push_enabled)
    .bind(NOT_REGISTERED)
    .bind(device.get::<String, _>("id"))
    .fetch_one(pool)
    .await?;
    let missed: i64 = row.get("missed");
    let error: String = row
        .get::<Option<String>, _>("error")
        .unwrap_or_else(|| NOT_REGISTERED.to_string());
    // Signing up again cures a dead address, but not Apple refusing the server.
    let address_problem = ["Unregistered", "BadDeviceToken", NOT_REGISTERED]
        .iter()
        .any(|reason| error.contains(reason));
    if signed_up && (missed == 0 || address_problem) {
        return Ok(None);
    }
    Ok(Some(NoAlerts {
        since: row.get("since"),
        missed,
        error: if signed_up {
            error
        } else {
            NOT_REGISTERED.to_string()
        },
    }))
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardQuery {
    #[serde(default)]
    q: String,
    channel: Option<String>,
    sender: Option<String>,
    device: Option<String>,
    id: Option<String>,
    #[serde(default)]
    show: Show,
    before: Option<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Show {
    #[default]
    All,
    Waiting,
    Missed,
}

/// Titles only. The page can administer Nod, so it never shows what an agent
/// wrote in a card's body, and it cannot answer one.
#[derive(Serialize)]
pub struct PanelCard {
    id: String,
    at: String,
    title: String,
    channel_id: Option<String>,
    sender_id: Option<String>,
    sender: String,
    status: String,
    ended_at: Option<String>,
    expires_at: Option<String>,
    people: i64,
    answer: Option<Answer>,
    reason: Option<String>,
    error: Option<String>,
    times: i64,
    alerts: Vec<Alert>,
}

#[derive(Serialize)]
struct Answer {
    kind: String,
    label: String,
    user_id: Option<String>,
    device: Option<String>,
    signed: bool,
}

#[derive(Serialize)]
struct Alert {
    device_id: String,
    device: String,
    platform: String,
    status: String,
    at: String,
    attempts: i64,
    error: Option<String>,
    missed: bool,
}

#[derive(Serialize)]
pub struct CardPage {
    cards: Vec<PanelCard>,
    next: Option<String>,
    waiting: i64,
}

pub async fn panel_cards(
    pool: &SqlitePool,
    query: &CardQuery,
    push_enabled: bool,
) -> Result<CardPage, ApiError> {
    let before = query.before.as_deref().map(decode_cursor).transpose()?;
    let words = serde_json::to_string(
        &query
            .q
            .to_lowercase()
            .split_whitespace()
            .take(8)
            .collect::<Vec<_>>(),
    )?;
    let missed = format!(
        "(c.status = 'refused' OR c.people = 0 OR EXISTS (SELECT 1 FROM push_deliveries p
            JOIN devices d ON d.id = p.device_id AND d.revoked_at IS NULL
            WHERE p.request_id = c.id AND {MISSED} AND (?6 IS NULL OR p.device_id = ?6)))"
    );
    let cards = "WITH c AS (
        SELECT r.id, r.created_at AS at, r.title, r.channel_id, r.created_by_issuer_token_id AS sender_id,
            COALESCE(t.name, 'Admin page') AS sender, r.status, COALESCE(r.resolved_at, r.updated_at) AS ended_at,
            r.expires_at, r.decision_json,
            (SELECT name FROM devices WHERE id = json_extract(r.decision_json, '$.actor_device_id')) AS answered_on, NULL AS reason, NULL AS error, 1 AS times,
            (SELECT COUNT(*) FROM request_recipients q WHERE q.request_id = r.id) AS people
        FROM requests r LEFT JOIN issuer_tokens t ON t.id = r.created_by_issuer_token_id
        UNION ALL
        SELECT f.id, f.last_at, COALESCE(f.title, 'Untitled card'), f.channel_id, f.issuer_token_id,
            COALESCE(t.name, 'Unknown sender'), 'refused', f.last_at, NULL, NULL, NULL, f.reason, f.error, f.times, -1
        FROM refused_cards f LEFT JOIN issuer_tokens t ON t.id = f.issuer_token_id)";
    let scope = "(?3 IS NULL OR c.channel_id = ?3) AND (?4 IS NULL OR c.sender_id = ?4)
        AND (?5 IS NULL OR c.id = ?5)
        AND (?6 IS NULL OR EXISTS (SELECT 1 FROM request_recipients q JOIN devices d ON d.user_id = q.user_id
             WHERE q.request_id = c.id AND d.id = ?6 AND d.created_at <= c.at))
        AND NOT EXISTS (SELECT 1 FROM json_each(?7) w WHERE instr(lower(c.title || ' ' || c.sender || ' ' ||
             COALESCE((SELECT n.name FROM channels n WHERE n.id = c.channel_id), c.channel_id, '')), w.value) = 0)";
    let show = match query.show {
        Show::All => "1",
        Show::Waiting => "c.status = 'pending'",
        Show::Missed => missed.as_str(),
    };
    let sql = format!(
        "{cards} SELECT c.* FROM c WHERE {scope} AND {show} AND (?8 IS NULL OR (c.at, c.id) < (?8, ?9))
         ORDER BY c.at DESC, c.id DESC LIMIT {}",
        PAGE + 1
    );
    let mut rows = sqlx::query(&sql)
        .bind(push_enabled)
        .bind(NOT_REGISTERED)
        .bind(&query.channel)
        .bind(&query.sender)
        .bind(&query.id)
        .bind(&query.device)
        .bind(&words)
        .bind(before.as_ref().map(|cursor| &cursor.0))
        .bind(before.as_ref().map(|cursor| &cursor.1))
        .fetch_all(pool)
        .await?;
    let more = rows.len() > PAGE;
    rows.truncate(PAGE);
    let mut page = CardPage {
        cards: rows.iter().map(card).collect::<Result<_, _>>()?,
        next: None,
        waiting: sqlx::query_scalar("SELECT COUNT(*) FROM requests WHERE status = 'pending'")
            .fetch_one(pool)
            .await?,
    };
    if let Some(last) = page.cards.last().filter(|_| more) {
        page.next = Some(URL_SAFE_NO_PAD.encode(serde_json::to_vec(&(&last.at, &last.id))?));
    }
    attach_alerts(pool, &mut page.cards, push_enabled).await?;
    Ok(page)
}

fn decode_cursor(value: &str) -> Result<(String, String), ApiError> {
    URL_SAFE_NO_PAD
        .decode(value)
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .ok_or_else(|| ApiError::BadRequest("invalid cursor".to_string()))
}

fn card(row: &SqliteRow) -> Result<PanelCard, ApiError> {
    let status: String = row.get("status");
    let decision: Option<Value> = row
        .get::<Option<&str>, _>("decision_json")
        .map(serde_json::from_str)
        .transpose()?;
    let text = |value: &Value, key: &str| value[key].as_str().map(ToOwned::to_owned);
    Ok(PanelCard {
        id: row.get("id"),
        at: row.get("at"),
        title: row.get("title"),
        channel_id: row.get("channel_id"),
        sender_id: row.get("sender_id"),
        sender: row.get("sender"),
        ended_at: (status != "pending").then(|| row.get("ended_at")),
        status,
        expires_at: row.get("expires_at"),
        people: row.get("people"),
        answer: decision.map(|decision| Answer {
            kind: text(&decision, "option_kind").unwrap_or_default(),
            label: text(&decision, "option_label").unwrap_or_default(),
            user_id: text(&decision, "actor_user_id"),
            device: row.get("answered_on"),
            signed: decision["signature"]["verified"] == true,
        }),
        reason: row.get("reason"),
        error: row.get("error"),
        times: row.get("times"),
        alerts: Vec::new(),
    })
}

async fn attach_alerts(
    pool: &SqlitePool,
    cards: &mut [PanelCard],
    push_enabled: bool,
) -> Result<(), ApiError> {
    let ids = serde_json::to_string(&cards.iter().map(|card| &card.id).collect::<Vec<_>>())?;
    let rows = sqlx::query(&format!(
        "SELECT p.request_id, p.device_id, d.name, d.platform, p.status, p.updated_at, p.attempts, p.error, {MISSED} AS missed
         FROM push_deliveries p JOIN devices d ON d.id = p.device_id
         WHERE p.request_id IN (SELECT value FROM json_each(?3)) ORDER BY d.name"
    ))
    .bind(push_enabled)
    .bind(NOT_REGISTERED)
    .bind(ids)
    .fetch_all(pool)
    .await?;
    for row in rows {
        let request_id: &str = row.get("request_id");
        if let Some(card) = cards.iter_mut().find(|card| card.id == request_id) {
            card.alerts.push(Alert {
                device_id: row.get("device_id"),
                device: row.get("name"),
                platform: row.get("platform"),
                status: row.get("status"),
                at: row.get("updated_at"),
                attempts: row.get("attempts"),
                error: row.get("error"),
                missed: row.get::<Option<bool>, _>("missed").unwrap_or(false),
            });
        }
    }
    Ok(())
}
