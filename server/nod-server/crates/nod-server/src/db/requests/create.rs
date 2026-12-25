use sha2::{Digest, Sha256};
use sqlx::{Row, Sqlite, SqliteConnection, Transaction};

use super::read::get_request_on;
use crate::{
    auth::new_id,
    db::{
        now_string,
        validation::{normalize_options, validate_id, validate_request},
    },
    error::ApiError,
    models::{
        CreateDecisionRequest, CreatedDecisionRequest, DecisionRequest, DecisionResolution,
        RequestOption,
    },
};

#[derive(Default)]
pub struct CreateRequestMetadata<'a> {
    pub created_by_issuer_token_id: Option<&'a str>,
    pub idempotency_key: Option<&'a str>,
}

pub async fn create_request(
    transaction: &mut Transaction<'_, Sqlite>,
    req: CreateDecisionRequest,
    metadata: CreateRequestMetadata<'_>,
) -> Result<CreatedDecisionRequest, ApiError> {
    validate_request(&req)?;
    validate_options(&req.options)?;
    let retry = IdempotencyBinding::for_request(&req, &metadata)?;
    let (request, deduped) =
        if let Some(exact) = retry.find_exact(transaction, &req.channel_id).await? {
            (exact, true)
        } else {
            let recipients =
                resolve_request_recipients(transaction, &req.channel_id, req.recipients.as_ref())
                    .await?;
            if let Some(pending) = reusable_pending_request(transaction, &req, &recipients).await? {
                retry
                    .bind(transaction, &req.channel_id, &pending.id)
                    .await?;
                (pending, true)
            } else {
                let fresh =
                    insert_new_request(transaction, req, &metadata, &recipients, &retry).await?;
                (fresh, false)
            }
        };
    Ok(CreatedDecisionRequest {
        request_id: request.id.clone(),
        request,
        deduped,
    })
}

async fn insert_new_request(
    connection: &mut SqliteConnection,
    req: CreateDecisionRequest,
    metadata: &CreateRequestMetadata<'_>,
    recipients: &[String],
    retry: &IdempotencyBinding<'_>,
) -> Result<DecisionRequest, ApiError> {
    // Only for a new card: an exact retry of an old create still gets its card.
    if req.expires_at.is_some_and(|at| at <= chrono::Utc::now()) {
        return Err(ApiError::BadRequest(
            "expires_at is already in the past".to_string(),
        ));
    }
    // The field stays in the signed card format, but nothing sends callbacks.
    if req.callback_url.is_some() {
        return Err(ApiError::BadRequest(
            "callback_url is no longer supported; read /decision or /wait".to_string(),
        ));
    }
    if req.answer_field.is_some() {
        return Err(ApiError::BadRequest(
            "answer_field is no longer supported; use an option with requires_text".to_string(),
        ));
    }
    let answer_field_json = req
        .answer_field
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let now = now_string();
    let id = new_id();
    let decision_resolution = req
        .decision_resolution
        .unwrap_or(DecisionResolution::Shared);
    let summary = request_summary(req.summary, &req.body_markdown);
    let notification = normalized_notification(req.notification);
    let options = normalize_options(req.options);

    sqlx::query(
        r#"
        INSERT INTO requests (
            id, channel_id, title, summary, body_markdown, fields_json, links_json,
            image_url, notification_json, dedupe_key, expires_at, status,
            created_at, updated_at, callback_url, decision_resolution, created_by_issuer_token_id, recipient_salt, explicit_recipients, answer_field_json
        )
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?, ?, ?, ?, ?, lower(hex(randomblob(32))), ?, ?)
        "#,
    )
    .bind(&id)
    .bind(&req.channel_id)
    .bind(req.title.trim())
    .bind(summary.trim())
    .bind(req.body_markdown.trim())
    .bind(serde_json::to_string(&req.fields)?)
    .bind(serde_json::to_string(&req.links)?)
    .bind(req.image_url)
    .bind(serde_json::to_string(&notification)?)
    .bind(req.dedupe_key)
    .bind(
        req.expires_at
            .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
    )
    .bind(&now)
    .bind(&now)
    .bind(req.callback_url)
    .bind(decision_resolution.as_str())
    .bind(metadata.created_by_issuer_token_id)
    .bind(req.recipients.is_some())
    .bind(answer_field_json)
    .execute(&mut *connection)
    .await?;

    for user_id in recipients {
        insert_request_recipient(connection, &id, user_id).await?;
    }

    for option in options {
        insert_option(connection, &id, option).await?;
    }

    // Keep the push outbox atomic with creation so a process restart between
    // committing the request and broadcasting it cannot lose push delivery. A
    // phone that is not signed up for alerts gets a row that says so.
    sqlx::query(
        "INSERT INTO push_deliveries(request_id,device_id,status,attempts,updated_at,error)
         SELECT ?,d.id,CASE WHEN d.push_token IS NULL THEN 'skipped' ELSE 'queued' END,0,?,
                CASE WHEN d.push_token IS NULL THEN ? END FROM devices d
         JOIN request_recipients r ON r.user_id=d.user_id AND r.request_id=?
         WHERE d.revoked_at IS NULL AND (d.push_token IS NOT NULL OR d.platform IN ('ios','watchos'))",
    )
    .bind(&id)
    .bind(&now)
    .bind(crate::db::push_deliveries::NOT_REGISTERED)
    .bind(&id)
    .execute(&mut *connection)
    .await?;

    retry.bind(connection, &req.channel_id, &id).await?;
    write_card(connection, &id).await?;
    get_request_on(connection, &id).await
}

/// Write the card's signed text from its stored fields. Never written twice: a
/// device may already have signed it.
pub(crate) async fn write_card(
    connection: &mut SqliteConnection,
    id: &str,
) -> Result<(), ApiError> {
    let wire = get_request_on(connection, id).await?.to_wire();
    let commitment = wire
        .signing
        .as_ref()
        .map_or("", |signing| signing.recipients_commitment.as_str());
    let text = nod_proto::card_text(&wire, commitment)
        .map_err(|error| ApiError::Internal(error.to_string()))?;
    sqlx::query("UPDATE requests SET card = ? WHERE id = ? AND card IS NULL")
        .bind(text)
        .bind(id)
        .execute(connection)
        .await?;
    Ok(())
}

fn request_summary(summary: String, body_markdown: &str) -> String {
    if summary.trim().is_empty() {
        body_markdown
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(160)
            .collect()
    } else {
        summary
    }
}

fn normalized_notification(
    mut notification: crate::models::RequestNotification,
) -> crate::models::RequestNotification {
    notification.title = normalized_optional_text(notification.title);
    notification.body = normalized_optional_text(notification.body);
    notification
}

fn normalized_optional_text(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

async fn insert_option(
    connection: &mut SqliteConnection,
    request_id: &str,
    option: RequestOption,
) -> Result<(), ApiError> {
    sqlx::query(
        r#"
        INSERT INTO request_options (
            request_id, option_id, kind, label, style, requires_text, text_placeholder,
            destructive, foreground, created_at, description
        )
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        "#,
    )
    .bind(request_id)
    .bind(option.id)
    .bind(option.kind.as_str())
    .bind(option.label)
    .bind(option.style)
    .bind(if option.requires_text { 1 } else { 0 })
    .bind(option.text_placeholder)
    .bind(if option.destructive { 1 } else { 0 })
    .bind(if option.foreground { 1 } else { 0 })
    .bind(now_string())
    .bind(option.description)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

async fn insert_request_recipient(
    connection: &mut SqliteConnection,
    request_id: &str,
    user_id: &str,
) -> Result<(), ApiError> {
    sqlx::query(
        r#"
        INSERT INTO request_recipients (request_id, user_id, created_at)
        VALUES (?, ?, ?)
        "#,
    )
    .bind(request_id)
    .bind(user_id)
    .bind(now_string())
    .execute(&mut *connection)
    .await?;
    Ok(())
}

async fn resolve_request_recipients(
    connection: &mut SqliteConnection,
    channel_id: &str,
    requested: Option<&Vec<String>>,
) -> Result<Vec<String>, ApiError> {
    let channel_exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM channels WHERE id = ?)")
            .bind(channel_id)
            .fetch_one(&mut *connection)
            .await?;
    if !channel_exists {
        return Err(ApiError::NotFound);
    }
    if let Some(requested) = requested {
        if requested.is_empty() {
            return Err(ApiError::BadRequest(
                "recipients must not be empty when provided".to_string(),
            ));
        }

        let mut recipients = Vec::with_capacity(requested.len());
        for user_id in requested {
            let user_id = user_id.trim();
            validate_id(user_id, "user id")?;
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM users WHERE id = ? AND deleted_at IS NULL)",
            )
            .bind(user_id)
            .fetch_one(&mut *connection)
            .await?;
            if !exists {
                return Err(ApiError::NotFound);
            }
            if !recipients.iter().any(|existing| existing == user_id) {
                recipients.push(user_id.to_string());
            }
        }
        return Ok(recipients);
    }

    let rows = sqlx::query(
        r#"
        SELECT user_id
        FROM user_channel_subscriptions
        JOIN users ON users.id = user_id AND users.deleted_at IS NULL
        WHERE channel_id = ? AND subscribed = 1
        ORDER BY user_id
        "#,
    )
    .bind(channel_id)
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows.into_iter().map(|row| row.get("user_id")).collect())
}

async fn reusable_pending_request(
    connection: &mut SqliteConnection,
    req: &CreateDecisionRequest,
    recipients: &[String],
) -> Result<Option<DecisionRequest>, ApiError> {
    let Some(key) = &req.dedupe_key else {
        return Ok(None);
    };
    let id: Option<String> = sqlx::query_scalar(
        "SELECT id FROM requests WHERE channel_id = ? AND dedupe_key = ? AND status = 'pending'",
    )
    .bind(&req.channel_id)
    .bind(key)
    .fetch_optional(&mut *connection)
    .await?;
    let Some(id) = id else { return Ok(None) };
    let pending = get_request_on(connection, &id).await?;
    // An answer counts only for the card it was given for. Alerts ask nothing, so an older one may stand for a newer.
    let asks = |options: &[RequestOption]| {
        options
            .iter()
            .any(|option| option.kind != crate::models::OptionKind::Dismiss)
    };
    if (asks(&req.options) || asks(&pending.options)) && !same_card(req, &pending, recipients) {
        return Err(ApiError::Conflict(
            "a different card with this dedupe_key is still waiting for an answer".into(),
        ));
    }
    Ok(Some(pending))
}

/// All but the deadline, which a retry may work out again.
fn same_card(
    req: &CreateDecisionRequest,
    pending: &DecisionRequest,
    recipients: &[String],
) -> bool {
    req.answer_field == pending.answer_field
        && req.title.trim() == pending.title
        && request_summary(req.summary.clone(), &req.body_markdown).trim() == pending.summary
        && req.body_markdown.trim() == pending.body_markdown
        && req.fields == pending.fields
        && req.links == pending.links
        && req.image_url == pending.image_url
        && normalized_notification(req.notification.clone()) == pending.notification
        && req.callback_url == pending.callback_url
        && normalize_options(req.options.clone()) == pending.options
        && recipients == pending.recipients
        && req
            .decision_resolution
            .clone()
            .unwrap_or(DecisionResolution::Shared)
            == pending.decision_resolution
}

fn validate_options(options: &[RequestOption]) -> Result<(), ApiError> {
    let mut ids = std::collections::HashSet::new();
    for option in options {
        validate_id(&option.id, "option id")?;
        if option.label.trim().is_empty() {
            return Err(ApiError::BadRequest("option label is required".to_string()));
        }
        if !says_what_it_signs(option) {
            return Err(ApiError::BadRequest(format!(
                "option \"{}\": an approve label starts with \"Approve\", a reject label with \"Reject\", and no other label uses those words",
                option.label
            )));
        }
        if !ids.insert(&option.id) {
            return Err(ApiError::BadRequest(
                "option IDs must be unique".to_string(),
            ));
        }
    }
    Ok(())
}

/// People go by the button's words, and the signature goes by its kind, so the two have to agree.
fn says_what_it_signs(option: &RequestOption) -> bool {
    use crate::models::OptionKind::{Approve, ApproveWithText, Reject, RejectWithText};
    let label = option.label.trim().to_lowercase();
    let (approves, rejects) = (label.contains("approv"), label.contains("reject"));
    match option.kind {
        Approve | ApproveWithText => label.starts_with("approve") && !rejects,
        Reject | RejectWithText => label.starts_with("reject") && !approves,
        _ => !approves && !rejects,
    }
}

struct IdempotencyBinding<'a> {
    scope: &'a str,
    key: Option<&'a str>,
    fingerprint: String,
}

impl<'a> IdempotencyBinding<'a> {
    fn for_request(
        req: &CreateDecisionRequest,
        metadata: &CreateRequestMetadata<'a>,
    ) -> Result<Self, ApiError> {
        let key = metadata.idempotency_key.map(str::trim);
        if key.is_some_and(|key| key.is_empty() || key.len() > 128) {
            return Err(ApiError::BadRequest(
                "idempotency_key must contain 1 to 128 bytes".to_string(),
            ));
        }
        let fingerprint = format!("{:x}", Sha256::digest(serde_json::to_vec(req)?));
        Ok(Self {
            scope: metadata.created_by_issuer_token_id.unwrap_or("admin"),
            key,
            fingerprint,
        })
    }

    async fn find_exact(
        &self,
        connection: &mut SqliteConnection,
        channel_id: &str,
    ) -> Result<Option<DecisionRequest>, ApiError> {
        let Some(key) = self.key else { return Ok(None) };
        let row = sqlx::query("SELECT request_id,fingerprint FROM request_idempotency WHERE scope=? AND channel_id=? AND key=?")
            .bind(self.scope)
            .bind(channel_id)
            .bind(key)
            .fetch_optional(&mut *connection)
            .await?;
        let Some(row) = row else { return Ok(None) };
        if row.get::<String, _>("fingerprint") != self.fingerprint {
            return Err(ApiError::Conflict(
                "idempotency_key was already used for different request content".to_string(),
            ));
        }
        let id: String = row.get("request_id");
        Ok(Some(get_request_on(connection, &id).await?))
    }

    async fn bind(
        &self,
        connection: &mut SqliteConnection,
        channel_id: &str,
        request_id: &str,
    ) -> Result<(), ApiError> {
        if let Some(key) = self.key {
            sqlx::query("INSERT INTO request_idempotency(scope,channel_id,key,fingerprint,request_id) VALUES(?,?,?,?,?)")
                .bind(self.scope)
                .bind(channel_id)
                .bind(key)
                .bind(&self.fingerprint)
                .bind(request_id)
                .execute(connection)
                .await?;
        }
        Ok(())
    }
}
