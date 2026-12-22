use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone)]
pub struct IssuerToken {
    pub id: String,
    /// None only for a token from before tokens belonged to one channel; its
    /// scopes still say what it may do until the owner picks a channel.
    pub channel_id: Option<String>,
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AdminIssuerToken {
    pub id: String,
    pub name: String,
    pub channel_id: Option<String>,
    pub scopes: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateIssuerTokenRequest {
    pub name: String,
    pub channel_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveIssuerTokenRequest {
    pub channel_id: String,
}

/// The only time the token itself is shown.
#[derive(Debug, Clone, Serialize)]
pub struct NewIssuerTokenResponse {
    pub id: String,
    pub name: String,
    pub channel_id: Option<String>,
    pub token: String,
}
