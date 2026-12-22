use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AdminUser {
    pub id: String,
    pub name: String,
    pub device_count: i64,
    pub subscribed_channel_count: i64,
    pub subscribed_channel_ids: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnrollmentCodeResponse {
    pub code: String,
    pub expires_at: DateTime<Utc>,
    /// Opens the app with the address and code filled in.
    pub link: Option<String>,
    pub qr: Option<EnrollmentQr>,
}

/// The link as an SVG path of dark squares on a `size` by `size` grid.
#[derive(Debug, Clone, Serialize)]
pub struct EnrollmentQr {
    pub size: usize,
    pub path: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateEnrollmentCodeRequest {
    #[serde(default)]
    pub expires_in_seconds: Option<i64>,
    /// The address to pair with when the server has no public_url set.
    #[serde(default)]
    pub server_url: Option<String>,
    #[serde(default)]
    pub(crate) confirm: crate::passkey::Proof,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateUserRequest {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateUserRequest {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateSubscriptionRequest {
    pub subscribed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminUserSubscriptionUpdate {
    pub channel_id: String,
    pub subscribed: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateUserSubscriptionsRequest {
    #[serde(default)]
    pub updates: Vec<AdminUserSubscriptionUpdate>,
}
