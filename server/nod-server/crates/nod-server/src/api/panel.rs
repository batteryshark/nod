//! The admin page's own reads.

use axum::{
    extract::{Query, State},
    http::HeaderMap,
    Json,
};
use serde::Serialize;

use crate::{
    audit::AuditHealth,
    auth, db,
    error::ApiError,
    models::{NotificationDeliveryMode, User},
    passkey::{self, Passkey},
    state::AppState,
};

#[derive(Serialize)]
pub(super) struct Overview {
    #[serde(flatten)]
    setup: db::Setup,
    /// The person new devices are added for.
    owner: Option<User>,
    passkeys: Vec<Passkey>,
    push: bool,
    public_url: Option<String>,
    retention_days: i64,
    audit: AuditHealth,
}

pub(super) async fn overview(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Overview>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let push = state.push.mode() == NotificationDeliveryMode::Push;
    Ok(Json(Overview {
        setup: db::panel_setup(&state.pool, push).await?,
        owner: db::owner(&state.pool).await?,
        passkeys: passkey::list(&state.pool).await?,
        push,
        public_url: state.config.public_url.clone(),
        retention_days: state.config.retention_days,
        audit: state.audit.health().await,
    }))
}

pub(super) async fn cards(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<db::CardQuery>,
) -> Result<Json<db::CardPage>, ApiError> {
    auth::require_admin(&headers, state.config.admin_token()).await?;
    let push = state.push.mode() == NotificationDeliveryMode::Push;
    Ok(Json(db::panel_cards(&state.pool, &query, push).await?))
}
