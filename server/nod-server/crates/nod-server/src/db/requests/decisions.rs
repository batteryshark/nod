use chrono::Utc;
use sqlx::{Sqlite, SqliteConnection, Transaction};

use super::read::get_request_on;
use crate::{
    db::{now_string, validation::implicit_dismiss_option},
    error::ApiError,
    models::{
        Decision, DecisionRequest, DecisionResolution, DecisionSignatureRecord, Device,
        RequestOption, RequestStatus, SubmitDecisionRequest,
    },
    signing,
};

pub struct DecisionSubmission<'a> {
    pub request_id: &'a str,
    pub option_id: &'a str,
    pub actor_device: Option<&'a Device>,
    pub actor_user_id: Option<&'a str>,
    pub decision: SubmitDecisionRequest,
}

pub async fn record_decision(
    transaction: &mut Transaction<'_, Sqlite>,
    submission: DecisionSubmission<'_>,
) -> Result<DecisionRequest, ApiError> {
    let request_id = submission.request_id;
    let request = get_request_on(transaction, request_id).await?;

    validate_value_submission(&request, &submission)?;
    authorize_deciding_actor(transaction, &request, &submission).await?;
    let option = pending_option(&request, submission.option_id)?;
    let decision =
        verify_decision_and_claim_nonce(transaction, &request, option, submission).await?;

    match request.decision_resolution {
        DecisionResolution::PerUser => record_recipient_answer(transaction, &decision).await?,
        DecisionResolution::Shared => resolve_shared_request(transaction, &decision).await?,
    }
    let updated = get_request_on(transaction, request_id).await?;
    crate::db::lifecycle::append_lifecycle_on(
        transaction,
        &updated,
        "nod.answer.recorded",
        Some(&decision),
    )
    .await?;
    Ok(updated)
}

fn validate_value_submission(
    request: &DecisionRequest,
    submission: &DecisionSubmission<'_>,
) -> Result<(), ApiError> {
    let submitted_decision = &submission.decision;
    if let Some(field) = &request.answer_field {
        if submission.option_id == "__nod_value_open"
            || submission.actor_device.is_none()
            || submission.actor_user_id != submission.actor_device.map(|d| d.user_id.as_str())
        {
            return Err(ApiError::BadRequest(
                "value decisions require an authenticated keyed device and real outcome".into(),
            ));
        }
        field
            .validate()
            .map_err(|e| ApiError::BadRequest(e.into()))?;
        field
            .validate_value(
                submitted_decision
                    .answer_value
                    .as_ref()
                    .ok_or_else(|| ApiError::BadRequest("explicit answer_value required".into()))?,
            )
            .map_err(|e| ApiError::BadRequest(e.into()))?;
        if submitted_decision
            .text
            .as_deref()
            .is_some_and(|v| v.trim().len() > 16384)
        {
            return Err(ApiError::BadRequest("notes exceed 16384 bytes".into()));
        }
        if submitted_decision
            .signature
            .as_ref()
            .and_then(|s| s.payload_version.as_deref())
            != Some(nod_proto::value_signing::VALUE_DECISION_PAYLOAD_VERSION)
        {
            return Err(ApiError::BadRequest(
                "nod-decision-v2 signature required".into(),
            ));
        }
    } else if submitted_decision.answer_value.is_some()
        || submitted_decision
            .signature
            .as_ref()
            .is_some_and(|s| s.payload_version.is_some())
    {
        return Err(ApiError::BadRequest(
            "ordinary request does not accept value payload".into(),
        ));
    }
    Ok(())
}

async fn authorize_deciding_actor(
    connection: &mut SqliteConnection,
    request: &DecisionRequest,
    submission: &DecisionSubmission<'_>,
) -> Result<(), ApiError> {
    if let Some(device) = submission.actor_device {
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM devices WHERE id = ? AND revoked_at IS NULL)",
        )
        .bind(&device.id)
        .fetch_one(connection)
        .await?;
        if !active {
            return Err(ApiError::Unauthorized);
        }
    }
    if let Some(user_id) = submission.actor_user_id {
        if !request
            .recipients
            .iter()
            .any(|recipient| recipient == user_id)
        {
            return Err(ApiError::Forbidden);
        }
    }
    Ok(())
}

fn pending_option(request: &DecisionRequest, option_id: &str) -> Result<RequestOption, ApiError> {
    // The expiry sweep owns the transition and its broadcast. A
    // rejected decision must not consume that pending transition.
    if request
        .expires_at
        .is_some_and(|expires_at| expires_at <= Utc::now())
    {
        return Err(ApiError::Conflict("request has expired".to_string()));
    }
    // For a non-expired card a missing option is still a 404, even after resolution.
    let option = request
        .options
        .iter()
        .find(|option| option.id == option_id)
        .cloned()
        .or_else(|| implicit_dismiss_option(request, option_id))
        .ok_or(ApiError::NotFound)?;
    if !matches!(request.status, RequestStatus::Pending) {
        return Err(ApiError::Conflict(
            "request is no longer pending".to_string(),
        ));
    }

    Ok(option)
}

async fn verify_decision_and_claim_nonce(
    connection: &mut SqliteConnection,
    request: &DecisionRequest,
    option: RequestOption,
    submission: DecisionSubmission<'_>,
) -> Result<Decision, ApiError> {
    let resolved_at = Utc::now();
    let text = submission
        .decision
        .text
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned);
    let signature = verified_decision_signature(
        connection,
        request,
        &option,
        submission.actor_device,
        text.as_deref(),
        submission.decision.signature.as_ref(),
        submission.decision.answer_value.as_ref(),
    )
    .await?;
    Ok(Decision {
        answer_value: submission.decision.answer_value,
        request_id: submission.request_id.to_string(),
        option_id: option.id,
        option_kind: option.kind,
        option_label: option.label,
        text,
        actor_user_id: submission.actor_user_id.map(ToOwned::to_owned),
        actor_device_id: submission.actor_device.map(|device| device.id.clone()),
        signature,
        resolved_at,
    })
}

async fn record_recipient_answer(
    connection: &mut SqliteConnection,
    decision: &Decision,
) -> Result<(), ApiError> {
    let Some(user_id) = &decision.actor_user_id else {
        return Err(ApiError::BadRequest(
            "per-user options require a user actor".to_string(),
        ));
    };
    let decision_json = serde_json::to_string(decision)?;
    let resolved_at = decision
        .resolved_at
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO request_user_decisions (request_id, user_id, decision_json, resolved_at)
         VALUES (?, ?, ?, ?)",
    )
    .bind(&decision.request_id)
    .bind(user_id)
    .bind(decision_json)
    .bind(&resolved_at)
    .execute(&mut *connection)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(ApiError::Conflict(
            "request was already handled by this user".to_string(),
        ));
    }

    // Each recipient resolves their own projection; the request closes after the last answer.
    let recipient_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM request_recipients WHERE request_id = ?")
            .bind(&decision.request_id)
            .fetch_one(&mut *connection)
            .await?;
    let decision_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM request_user_decisions WHERE request_id = ?")
            .bind(&decision.request_id)
            .fetch_one(&mut *connection)
            .await?;
    if recipient_count > 0 && decision_count >= recipient_count {
        sqlx::query(
            "UPDATE requests SET status = 'resolved', resolved_at = ?, updated_at = ?
             WHERE id = ? AND status = 'pending'",
        )
        .bind(&resolved_at)
        .bind(&resolved_at)
        .bind(&decision.request_id)
        .execute(connection)
        .await?;
    } else {
        sqlx::query("UPDATE requests SET updated_at = ? WHERE id = ?")
            .bind(&resolved_at)
            .bind(&decision.request_id)
            .execute(connection)
            .await?;
    }
    Ok(())
}

async fn resolve_shared_request(
    connection: &mut SqliteConnection,
    decision: &Decision,
) -> Result<(), ApiError> {
    let decision_json = serde_json::to_string(decision)?;
    let resolved_at_text = decision
        .resolved_at
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let updated = sqlx::query(
        r#"
        UPDATE requests
        SET status = 'resolved',
            decision_json = ?,
            resolved_at = ?,
            updated_at = ?
        WHERE id = ? AND status = 'pending'
        "#,
    )
    .bind(decision_json)
    .bind(&resolved_at_text)
    .bind(&resolved_at_text)
    .bind(&decision.request_id)
    .execute(connection)
    .await?;

    if updated.rows_affected() == 0 {
        return Err(ApiError::Conflict(
            "request was already handled".to_string(),
        ));
    }

    Ok(())
}

async fn verified_decision_signature(
    connection: &mut SqliteConnection,
    request: &DecisionRequest,
    option: &RequestOption,
    actor_device: Option<&Device>,
    text: Option<&str>,
    provided: Option<&crate::models::SubmitDecisionSignature>,
    answer_value: Option<&nod_proto::AnswerValue>,
) -> Result<Option<DecisionSignatureRecord>, ApiError> {
    // Only internal transitions (expiry, implicit resolution) run without a
    // device actor; they never carry a signature.
    let Some(actor_device) = actor_device else {
        if provided.is_some() {
            return Err(ApiError::BadRequest(
                "decision signatures require a device actor".to_string(),
            ));
        }
        return Ok(None);
    };

    // A device decision is only ever recorded with a verified signature. Rows
    // enrolled before keys were mandatory stay readable but cannot decide.
    let device_has_key = actor_device
        .signing_public_key
        .as_deref()
        .is_some_and(|key| !key.trim().is_empty())
        && actor_device
            .signing_key_id
            .as_deref()
            .is_some_and(|key_id| !key_id.trim().is_empty());
    if !device_has_key {
        return Err(ApiError::BadRequest(
            "device does not have a registered signing key".to_string(),
        ));
    }
    let Some(provided) = provided else {
        return Err(ApiError::BadRequest(
            "signed decision payload is required".to_string(),
        ));
    };

    let (request_digest, signing_payload) = signing::verify_value_decision_signature(
        request,
        option,
        actor_device,
        text,
        provided,
        answer_value,
    )?;
    // Record the nonce after verification so invalid attempts cannot burn a valid nonce.
    insert_decision_nonce(
        connection,
        &actor_device.id,
        &provided.key_id,
        &provided.nonce,
    )
    .await?;
    Ok(Some(DecisionSignatureRecord {
        payload_version: provided.payload_version.clone(),
        key_id: provided.key_id.clone(),
        algorithm: provided.algorithm.clone(),
        nonce: provided.nonce.clone(),
        signed_at: provided.signed_at.clone(),
        request_digest,
        signing_payload,
        signature: provided.signature.clone(),
        verified: true,
        public_key: actor_device.signing_public_key.clone(),
    }))
}

async fn insert_decision_nonce(
    connection: &mut SqliteConnection,
    device_id: &str,
    key_id: &str,
    nonce: &str,
) -> Result<(), ApiError> {
    let inserted = sqlx::query(
        r#"
        INSERT OR IGNORE INTO decision_nonces (device_id, key_id, nonce, used_at)
        VALUES (?, ?, ?, ?)
        "#,
    )
    .bind(device_id)
    .bind(key_id)
    .bind(nonce)
    .bind(now_string())
    .execute(connection)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(ApiError::Conflict(
            "decision signature nonce has already been used".to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn expired_submission_leaves_the_expiry_sweep_able_to_broadcast() {
        let directory = tempfile::tempdir().unwrap();
        let mut config = crate::config::Config::with_admin_token("test");
        config.database_url = format!("sqlite://{}", directory.path().join("nod.sqlite").display());
        config.data_dir = directory.path().to_path_buf();
        let pool = crate::db::connect(&config).await.unwrap();
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let created = crate::db::create_request(
            &mut tx,
            serde_json::from_value(serde_json::json!({"title":"Expired"})).unwrap(),
            crate::db::CreateRequestMetadata::default(),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        sqlx::query("UPDATE requests SET expires_at='2000-01-01T00:00:00.000Z' WHERE id=?")
            .bind(&created.request_id)
            .execute(&pool)
            .await
            .unwrap();
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let result = record_decision(
            &mut tx,
            DecisionSubmission {
                request_id: &created.request_id,
                option_id: "dismiss",
                actor_device: None,
                actor_user_id: Some("owner"),
                decision: serde_json::from_value(serde_json::json!({})).unwrap(),
            },
        )
        .await;
        assert!(matches!(result, Err(ApiError::Conflict(_))));
        tx.rollback().await.unwrap();
        sqlx::raw_sql("CREATE TRIGGER fail_expiry BEFORE INSERT ON lifecycle_events WHEN NEW.kind='nod.request.expired' BEGIN SELECT RAISE(ABORT,'injected'); END;")
            .execute(&pool).await.unwrap();
        assert!(crate::db::expire_due_requests(&pool).await.is_err());
        let status: String = sqlx::query_scalar("SELECT status FROM requests WHERE id=?")
            .bind(&created.request_id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(status, "pending");
        sqlx::query("DROP TRIGGER fail_expiry")
            .execute(&pool)
            .await
            .unwrap();
        let expired = crate::db::expire_due_requests(&pool).await.unwrap();
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].id, created.request_id);
        assert!(crate::db::expire_due_requests(&pool)
            .await
            .unwrap()
            .is_empty());
    }
}
