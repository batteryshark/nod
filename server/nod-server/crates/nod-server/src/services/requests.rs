use crate::{
    auth, db,
    error::ApiError,
    models::{
        CreateDecisionRequest, CreatedDecisionRequest, DecisionRequest, Device, RequestStatus,
        SubmitDecisionRequest,
    },
    state::AppState,
    sync,
};
use std::time::Duration;
use tokio::time::timeout;

pub(crate) struct WaitForDecision {
    pub request: DecisionRequest,
    pub timed_out: bool,
}

pub(crate) async fn create(
    state: &AppState,
    request: CreateDecisionRequest,
    metadata: db::CreateRequestMetadata<'_>,
) -> Result<CreatedDecisionRequest, ApiError> {
    let mut tx = state.pool.begin_with("BEGIN IMMEDIATE").await?;
    let response = db::create_request(&mut tx, request, metadata).await?;
    tx.commit().await?;
    if response.deduped {
        state
            .audit
            .record("request.deduped", &response.request)
            .await;
    } else {
        state
            .audit
            .record("request.created", &response.request)
            .await;
        let _ = state.sync.send(sync::request("created", &response.request));
    }
    Ok(response)
}

pub(crate) async fn cancel(
    state: &AppState,
    request_id: &str,
) -> Result<DecisionRequest, ApiError> {
    let request = db::cancel_request(&state.pool, request_id).await?;
    state.audit.record("request.cancelled", &request).await;
    let _ = state.sync.send(sync::request("cancelled", &request));
    Ok(request)
}

pub(crate) async fn record_decision(
    state: &AppState,
    device: &Device,
    request_id: &str,
    option_id: &str,
    decision: SubmitDecisionRequest,
) -> Result<DecisionRequest, ApiError> {
    // The canonical request drives audit and fanout: a shared resolution must
    // reach every recipient, so nothing here may see a per-user projection.
    let mut tx = state.pool.begin_with("BEGIN IMMEDIATE").await?;
    let request = db::record_decision(
        &mut tx,
        db::DecisionSubmission {
            request_id,
            option_id,
            actor_device: Some(device),
            actor_user_id: Some(&device.user_id),
            decision,
        },
    )
    .await?;
    tx.commit().await?;
    state.audit.record("decision.recorded", &request).await;
    let envelope = if request.decision_resolution == crate::models::DecisionResolution::PerUser {
        sync::request_for_users("resolved", &request, vec![device.user_id.clone()])
    } else {
        sync::request("resolved", &request)
    };
    let _ = state.sync.send(envelope);
    // The actor's response is their own projection, same as any device read.
    db::request_for_user(&state.pool, request_id, &device.user_id).await
}

pub(crate) async fn request_for_principal(
    state: &AppState,
    principal: &auth::Principal,
    request_id: &str,
) -> Result<DecisionRequest, ApiError> {
    match principal {
        auth::Principal::Device(device) => {
            if !db::request_visible_to_user(&state.pool, request_id, &device.user_id).await? {
                return Err(ApiError::Forbidden);
            }
            db::request_for_user(&state.pool, request_id, &device.user_id).await
        }
        _ => {
            let request = db::get_request(&state.pool, request_id).await?;
            require_read(state, principal, &request).await?;
            Ok(request)
        }
    }
}

/// A sender reads its channel, and its own cards wherever they are: it may have
/// been moved while a card was waiting.
pub(crate) async fn require_read(
    state: &AppState,
    principal: &auth::Principal,
    request: &DecisionRequest,
) -> Result<(), ApiError> {
    if let auth::Principal::Issuer(token) = principal {
        let creator = db::request_created_by_issuer_token_id(&state.pool, &request.id).await?;
        if token.channel_id.is_some() && creator.as_deref() == Some(token.id.as_str()) {
            return Ok(());
        }
    }
    auth::require_request_read(principal, &request.channel_id)
}

pub(crate) async fn wait_for_decision(
    state: &AppState,
    request_id: &str,
    device_user_id: Option<&str>,
    wait_for: Duration,
) -> Result<WaitForDecision, ApiError> {
    let mut rx = state.sync.subscribe();
    let poll = async {
        loop {
            let request = if let Some(user_id) = device_user_id {
                db::request_for_user(&state.pool, request_id, user_id).await?
            } else {
                db::get_request(&state.pool, request_id).await?
            };
            if !matches!(request.status, RequestStatus::Pending) {
                return Ok::<_, ApiError>(request);
            }
            // Broadcasts are the fast path; polling keeps waits correct if a message is missed.
            tokio::select! {
                _ = rx.recv() => {},
                _ = tokio::time::sleep(Duration::from_millis(500)) => {},
            }
        }
    };
    match timeout(wait_for, poll).await {
        Ok(Ok(request)) => Ok(WaitForDecision {
            request,
            timed_out: false,
        }),
        Ok(Err(err)) => Err(err),
        Err(_) => {
            let request = if let Some(user_id) = device_user_id {
                db::request_for_user(&state.pool, request_id, user_id).await?
            } else {
                db::get_request(&state.pool, request_id).await?
            };
            Ok(WaitForDecision {
                request,
                timed_out: true,
            })
        }
    }
}
