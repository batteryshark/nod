use std::time::Duration;

use axum::{
    body::Bytes,
    extract::{rejection::JsonRejection, Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;

use super::responses::{
    CreateRequestResponse, RequestDecisionResponse, RequestResponse, RequestsResponse,
};
use crate::{
    auth, db,
    error::ApiError,
    models::{
        CardField, CardLink, CreateDecisionRequest, DecisionResolution, RequestNotification,
        RequestOption, SubmitDecisionRequest,
    },
    services,
    state::AppState,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CreateRequestRequest {
    #[serde(default, deserialize_with = "nod_proto::answer::deserialize_present")]
    answer_field: Option<nod_proto::AnswerField>,
    #[serde(default = "default_channel")]
    channel_id: String,
    #[serde(default)]
    pub(super) idempotency_key: Option<String>,
    #[serde(default)]
    recipients: Option<Vec<String>>,
    #[serde(default)]
    decision_resolution: Option<DecisionResolution>,
    title: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    body_markdown: String,
    #[serde(default)]
    fields: Vec<CardField>,
    #[serde(default)]
    links: Vec<CardLink>,
    #[serde(default)]
    image_url: Option<String>,
    #[serde(default)]
    notification: RequestNotification,
    #[serde(default)]
    dedupe_key: Option<String>,
    #[serde(default)]
    expires_at: Option<DateTime<Utc>>,
    #[serde(default)]
    options: Vec<RequestOption>,
    #[serde(default)]
    callback_url: Option<String>,
    #[serde(default)]
    template_id: Option<String>,
    #[serde(default)]
    template_version: Option<String>,
    #[serde(default)]
    variables: Option<Value>,
}

fn default_channel() -> String {
    "default".to_string()
}

pub(super) fn value_capable(headers: &HeaderMap) -> bool {
    headers
        .get("Nod-Request-Contract")
        .and_then(|h| h.to_str().ok())
        == Some("single-value-v1")
}

fn guard_value_read(
    request: &crate::models::DecisionRequest,
    principal: &auth::Principal,
    headers: &HeaderMap,
) -> Result<(), ApiError> {
    if request.answer_field.is_some()
        && matches!(principal, auth::Principal::Device(_))
        && !value_capable(headers)
    {
        return Err(ApiError::ClientUpdateRequired);
    }
    Ok(())
}

impl From<CreateRequestRequest> for CreateDecisionRequest {
    fn from(req: CreateRequestRequest) -> Self {
        // Accept template metadata while storing only the rendered request snapshot.
        let _template_snapshot = (&req.template_id, &req.template_version, &req.variables);
        Self {
            answer_field: req.answer_field,
            channel_id: req.channel_id,
            recipients: req.recipients,
            decision_resolution: req.decision_resolution,
            title: req.title,
            summary: req.summary,
            body_markdown: req.body_markdown,
            fields: req.fields,
            links: req.links,
            image_url: req.image_url,
            notification: req.notification,
            dedupe_key: req.dedupe_key,
            expires_at: req.expires_at,
            options: req.options,
            callback_url: req.callback_url,
        }
    }
}

/// A refused card is recorded before the sender hears about it, so the owner can
/// see what a failing script could not say.
pub(super) async fn create_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let refusal = match create_from_sender(&state, &headers, &body).await {
        Ok(created) => return Json(created).into_response(),
        Err(refusal) => refusal,
    };
    let (status, message) = match &refusal {
        Refusal::Api(error) => (error.status(), error.to_string()),
        Refusal::Json(rejection) => (rejection.status(), rejection.body_text()),
    };
    if status.is_client_error() {
        let card: Value = serde_json::from_slice(&body).unwrap_or_default();
        let refused = db::RefusedCard {
            token: auth::bearer_token(&headers).ok(),
            title: card["title"].as_str(),
            channel_id: card["channel_id"].as_str().or(Some("default")),
            status: status.as_u16(),
            message: &message,
        };
        if let Err(error) = db::record_refused_card(&state.pool, refused).await {
            tracing::error!(%error, "failed to record a refused card");
        }
    }
    match refusal {
        Refusal::Api(error) => error.into_response(),
        Refusal::Json(rejection) => rejection.into_response(),
    }
}

enum Refusal {
    Api(ApiError),
    Json(JsonRejection),
}

impl From<ApiError> for Refusal {
    fn from(error: ApiError) -> Self {
        Self::Api(error)
    }
}

impl From<JsonRejection> for Refusal {
    fn from(rejection: JsonRejection) -> Self {
        Self::Json(rejection)
    }
}

async fn create_from_sender(
    state: &AppState,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<CreateRequestResponse, Refusal> {
    let principal = auth::authenticate(headers, &state.pool, state.config.admin_token()).await?;
    let Json(mut req) = Json::<CreateRequestRequest>::from_bytes(body)?;
    let created_by_issuer_token_id = match &principal {
        auth::Principal::Issuer(token) => {
            // The token decides the channel, whatever the card names. A sender
            // can be moved, or its channel deleted, without touching its script.
            if let Some(channel_id) = &token.channel_id {
                req.channel_id = channel_id.clone();
            }
            Some(token.id.as_str())
        }
        _ => None,
    };
    auth::require_request_write(&principal, &req.channel_id)?;
    let idempotency_key = req.idempotency_key.clone();
    let response = services::requests::create(
        state,
        req.into(),
        db::CreateRequestMetadata {
            created_by_issuer_token_id,
            idempotency_key: idempotency_key.as_deref(),
        },
    )
    .await?;
    Ok(CreateRequestResponse::from_created_request(&response))
}

pub(super) async fn list_requests(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ListRequestsQuery>,
) -> Result<Json<RequestsResponse>, ApiError> {
    let device = auth::require_device(&headers, &state.pool).await?;
    let requests = db::list_requests_for_device(
        &state.pool,
        db::ListRequestsForDevice {
            device_id: &device.id,
            channel_id: query.channel_id.as_deref(),
            include_cleared: query.include_cleared.unwrap_or(false),
            handled_limit: query.limit.unwrap_or(100),
            retention_days: state.config.retention_days,
            search: query.search.as_deref(),
            before: query.before.as_deref(),
        },
    )
    .await?;
    Ok(Json(
        RequestsResponse::from_page(requests.requests, requests.next_cursor)
            .contract(value_capable(&headers)),
    ))
}

pub(super) async fn get_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(request_id): Path<String>,
) -> Result<Json<RequestResponse>, ApiError> {
    let principal = auth::authenticate(&headers, &state.pool, state.config.admin_token()).await?;
    let request =
        services::requests::request_for_principal(&state, &principal, &request_id).await?;
    Ok(Json(RequestResponse::from_request(&request).contract(
        !matches!(principal, auth::Principal::Device(_)) || value_capable(&headers),
    )))
}

pub(super) async fn cancel_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(request_id): Path<String>,
) -> Result<Json<RequestResponse>, ApiError> {
    let principal = auth::authenticate(&headers, &state.pool, state.config.admin_token()).await?;
    let request = db::get_request(&state.pool, &request_id).await?;
    if let auth::Principal::Issuer(token) = &principal {
        let creator = db::request_created_by_issuer_token_id(&state.pool, &request_id).await?;
        if creator.as_deref() != Some(token.id.as_str()) {
            return Err(ApiError::Forbidden);
        }
        if token.channel_id.is_none() {
            auth::require_request_cancel(&principal, &request.channel_id)?;
        }
    } else {
        auth::require_request_cancel(&principal, &request.channel_id)?;
    }
    let request = services::requests::cancel(&state, &request_id).await?;
    Ok(Json(RequestResponse::from_request(&request)))
}

pub(super) async fn get_request_decision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(request_id): Path<String>,
) -> Result<Json<RequestDecisionResponse>, ApiError> {
    let principal = auth::authenticate(&headers, &state.pool, state.config.admin_token()).await?;
    let request =
        services::requests::request_for_principal(&state, &principal, &request_id).await?;
    guard_value_read(&request, &principal, &headers)?;
    Ok(Json(RequestDecisionResponse::from_request(&request)))
}

pub(super) async fn wait_for_request_decision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(request_id): Path<String>,
    Query(query): Query<WaitQuery>,
) -> Result<Json<RequestDecisionResponse>, ApiError> {
    let principal = auth::authenticate(&headers, &state.pool, state.config.admin_token()).await?;
    let initial_request = db::get_request(&state.pool, &request_id).await?;
    let device_user_id = match &principal {
        auth::Principal::Device(device) => {
            if !db::request_visible_to_user(&state.pool, &request_id, &device.user_id).await? {
                return Err(ApiError::Forbidden);
            }
            Some(device.user_id.clone())
        }
        _ => {
            services::requests::require_read(&state, &principal, &initial_request).await?;
            None
        }
    };
    let wait_for = Duration::from_secs(query.timeout_seconds.unwrap_or(55).clamp(1, 60));
    guard_value_read(&initial_request, &principal, &headers)?;
    let waited = services::requests::wait_for_decision(
        &state,
        &request_id,
        device_user_id.as_deref(),
        wait_for,
    )
    .await?;
    let mut response = RequestDecisionResponse::from_request(&waited.request);
    if waited.timed_out {
        response.mark_timed_out();
    }
    Ok(Json(response))
}

pub(super) async fn submit_option(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((request_id, option_id)): Path<(String, String)>,
    Json(req): Json<SubmitDecisionRequest>,
) -> Result<Json<RequestResponse>, ApiError> {
    let device = auth::require_device(&headers, &state.pool).await?;
    let request =
        services::requests::record_decision(&state, &device, &request_id, &option_id, req).await?;
    Ok(Json(
        RequestResponse::from_request(&request).contract(value_capable(&headers)),
    ))
}

#[derive(Debug, Deserialize)]
pub(super) struct ListRequestsQuery {
    channel_id: Option<String>,
    include_cleared: Option<bool>,
    limit: Option<i64>,
    search: Option<String>,
    before: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct WaitQuery {
    timeout_seconds: Option<u64>,
}
