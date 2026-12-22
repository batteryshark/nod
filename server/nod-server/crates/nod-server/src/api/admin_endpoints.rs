use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    Json,
};
use serde::Deserialize;
use serde_json::json;

use super::requests::CreateRequestRequest;
use super::responses::{
    AdminDevicesResponse, AdminIssuerTokensResponse, AdminUsersResponse, ChannelResponse,
    ChannelsResponse, CreateRequestResponse, EnrollmentResponse, IssuerTokenResponse, OkResponse,
    UserResponse,
};
use crate::{
    auth, db,
    error::ApiError,
    models::{
        CreateChannelRequest, CreateEnrollmentCodeRequest, CreateIssuerTokenRequest,
        CreateUserRequest, MoveIssuerTokenRequest, UpdateSubscriptionRequest, UpdateUserRequest,
        UpdateUserSubscriptionsRequest,
    },
    passkey::{self, Proof, Purpose, Registration},
    services,
    state::AppState,
    sync,
};

pub(super) async fn list_admin_channels(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ChannelsResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let channels = db::list_channels(&state.pool).await?;
    Ok(Json(ChannelsResponse { channels }))
}

pub(super) async fn list_admin_users(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AdminUsersResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let users = db::list_users_for_admin(&state.pool).await?;
    Ok(Json(AdminUsersResponse { users }))
}

pub(super) async fn create_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateUserRequest>,
) -> Result<Json<UserResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let user = db::create_user(&state.pool, req).await?;
    state.audit.record("user.upserted", &user).await;
    let _ = state.sync.send(sync::device_update(
        "user_updated",
        json!({ "user_id": &user.id }),
    ));
    Ok(Json(UserResponse { user }))
}

pub(super) async fn update_admin_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    Json(req): Json<UpdateUserRequest>,
) -> Result<Json<UserResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let user = db::update_user(&state.pool, &user_id, req).await?;
    state.audit.record("user.updated", &user).await;
    let _ = state.sync.send(sync::device_update(
        "user_updated",
        json!({ "user_id": &user.id }),
    ));
    Ok(Json(UserResponse { user }))
}

pub(super) async fn delete_admin_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> Result<Json<OkResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    db::delete_user(&state.pool, &user_id).await?;
    state
        .audit
        .record("user.deleted", &json!({ "user_id": &user_id }))
        .await;
    let _ = state.sync.send(sync::device_update(
        "user_deleted",
        json!({ "user_id": &user_id }),
    ));
    Ok(Json(OkResponse::ok()))
}

pub(super) async fn create_enrollment_code(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    Json(req): Json<CreateEnrollmentCodeRequest>,
) -> Result<Json<EnrollmentResponse>, ApiError> {
    passkey::require_presence(&state, &headers, &req.confirm, Purpose::AddDevice).await?;
    let enrollment = db::create_enrollment_code(
        &state.pool,
        &user_id,
        &req,
        state.config.public_url.as_deref(),
    )
    .await?;
    state
        .audit
        .record(
            "enrollment_code.created",
            &json!({ "user_id": &user_id, "expires_at": enrollment.expires_at }),
        )
        .await;
    Ok(Json(enrollment))
}

pub(super) async fn list_admin_user_subscriptions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> Result<Json<ChannelsResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let channels = db::list_user_subscriptions_for_admin(&state.pool, &user_id).await?;
    Ok(Json(ChannelsResponse { channels }))
}

pub(super) async fn update_admin_user_subscriptions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    Json(req): Json<UpdateUserSubscriptionsRequest>,
) -> Result<Json<ChannelsResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let updates = req.updates;
    let channels = db::update_user_subscriptions_for_admin(&state.pool, &user_id, &updates).await?;
    if !updates.is_empty() {
        state
            .audit
            .record(
                "user.subscription_updated",
                &json!({ "user_id": &user_id, "updates": &updates }),
            )
            .await;
        let _ = state.sync.send(sync::targeted_envelope(
            "subscription_updated",
            json!({ "user_id": &user_id, "updates": &updates }),
            vec![user_id.clone()],
        ));
    }
    Ok(Json(ChannelsResponse { channels }))
}

pub(super) async fn create_channel(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateChannelRequest>,
) -> Result<Json<ChannelResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let channel = db::create_channel(&state.pool, req).await?;
    state.audit.record("channel.upserted", &channel).await;
    let _ = state
        .sync
        .send(sync::channel_update("channel_updated", &channel));
    Ok(Json(ChannelResponse { channel }))
}

#[derive(Deserialize)]
pub(super) struct DeleteChannelQuery {
    move_senders_to: Option<String>,
}

pub(super) async fn delete_admin_channel(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(channel_id): Path<String>,
    Query(query): Query<DeleteChannelQuery>,
) -> Result<Json<OkResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    db::delete_channel(&state.pool, &channel_id, query.move_senders_to.as_deref()).await?;
    state
        .audit
        .record(
            "channel.deleted",
            &json!({ "channel_id": &channel_id, "senders_moved_to": &query.move_senders_to }),
        )
        .await;
    let _ = state.sync.send(sync::device_update(
        "channel_deleted",
        json!({ "channel_id": &channel_id }),
    ));
    Ok(Json(OkResponse::ok()))
}

pub(super) async fn list_admin_devices(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AdminDevicesResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let devices = db::list_devices_for_admin(&state.pool).await?;
    Ok(Json(AdminDevicesResponse { devices }))
}

pub(super) async fn delete_admin_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(device_id): Path<String>,
) -> Result<Json<OkResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    db::delete_device(&state.pool, &device_id).await?;
    state
        .audit
        .record("device.revoked", &json!({ "device_id": &device_id }))
        .await;
    let _ = state.sync.send(sync::device_update(
        "device_revoked",
        json!({ "device_id": &device_id }),
    ));
    Ok(Json(OkResponse::ok()))
}

pub(super) async fn update_admin_subscription(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((device_id, channel_id)): Path<(String, String)>,
    Json(req): Json<UpdateSubscriptionRequest>,
) -> Result<Json<OkResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    db::get_device(&state.pool, &device_id).await?;
    db::set_subscription(&state.pool, &device_id, &channel_id, req.subscribed).await?;
    state
        .audit
        .record(
            "device.subscription_updated",
            &json!({
                "device_id": &device_id,
                "channel_id": &channel_id,
                "subscribed": req.subscribed
            }),
        )
        .await;
    let _ = state.sync.send(sync::device_update(
        "subscription_updated",
        json!({ "device_id": &device_id, "channel_id": &channel_id, "subscribed": req.subscribed }),
    ));
    Ok(Json(OkResponse::ok()))
}

pub(super) async fn list_admin_issuer_tokens(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AdminIssuerTokensResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let tokens = db::list_issuer_tokens_for_admin(&state.pool).await?;
    Ok(Json(AdminIssuerTokensResponse { tokens }))
}

pub(super) async fn create_issuer_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateIssuerTokenRequest>,
) -> Result<Json<IssuerTokenResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let response = db::create_issuer_token(&state.pool, req).await?;
    state
        .audit
        .record(
            "issuer_token.created",
            &json!({ "id": response.id, "name": response.name, "channel_id": response.channel_id }),
        )
        .await;
    Ok(Json(response))
}

pub(super) async fn revoke_admin_issuer_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(token_id): Path<String>,
) -> Result<Json<OkResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    db::revoke_issuer_token(&state.pool, &token_id).await?;
    state
        .audit
        .record("issuer_token.revoked", &json!({ "id": &token_id }))
        .await;
    Ok(Json(OkResponse::ok()))
}

pub(super) async fn create_admin_test_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreateRequestRequest>,
) -> Result<Json<CreateRequestResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let idempotency_key = req.idempotency_key.clone();
    let response = services::requests::create(
        &state,
        req.into(),
        db::CreateRequestMetadata {
            created_by_issuer_token_id: None,
            idempotency_key: idempotency_key.as_deref(),
        },
    )
    .await?;
    Ok(Json(CreateRequestResponse::from_created_request(&response)))
}

pub(super) async fn move_admin_issuer_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(token_id): Path<String>,
    Json(req): Json<MoveIssuerTokenRequest>,
) -> Result<Json<OkResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    db::move_issuer_token(&state.pool, &token_id, &req.channel_id).await?;
    let entry = json!({ "id": &token_id, "channel_id": &req.channel_id });
    state.audit.record("issuer_token.moved", &entry).await;
    Ok(Json(OkResponse::ok()))
}

pub(super) async fn replace_admin_issuer_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(token_id): Path<String>,
) -> Result<Json<IssuerTokenResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let response = db::replace_issuer_token(&state.pool, &token_id).await?;
    let entry = json!({ "id": &token_id });
    state.audit.record("issuer_token.replaced", &entry).await;
    Ok(Json(response))
}

pub(super) async fn restore_admin_issuer_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(token_id): Path<String>,
) -> Result<Json<OkResponse>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    db::restore_issuer_token(&state.pool, &token_id).await?;
    let entry = json!({ "id": &token_id });
    state.audit.record("issuer_token.restored", &entry).await;
    Ok(Json(OkResponse::ok()))
}

#[derive(Deserialize)]
pub(super) struct CreatePasskeyRequest {
    #[serde(default)]
    confirm: Proof,
    passkey: Registration,
}

pub(super) async fn create_passkey(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<CreatePasskeyRequest>,
) -> Result<Json<OkResponse>, ApiError> {
    passkey::require_presence(&state, &headers, &req.confirm, Purpose::ChangePasskeys).await?;
    passkey::register(&state, &req.passkey).await?;
    state.audit.record("passkey.added", &json!({})).await;
    Ok(Json(OkResponse::ok()))
}

pub(super) async fn delete_passkey(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(passkey_id): Path<String>,
    Json(confirm): Json<Proof>,
) -> Result<Json<OkResponse>, ApiError> {
    passkey::require_presence(&state, &headers, &confirm, Purpose::ChangePasskeys).await?;
    passkey::remove(&state.pool, &passkey_id).await?;
    let entry = json!({ "id": &passkey_id });
    state.audit.record("passkey.removed", &entry).await;
    Ok(Json(OkResponse::ok()))
}
