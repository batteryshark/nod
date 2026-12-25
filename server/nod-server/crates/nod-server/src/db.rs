use chrono::Utc;

mod channels;
mod connection;
mod devices;
mod enrollment;
mod issuer_tokens;
mod panel;
pub(crate) mod push_deliveries;
mod refused;
mod requests;
mod rows;
mod subscriptions;
mod users;
mod validation;

pub use channels::{
    create_channel, delete_channel, get_channel, list_channels, list_channels_for_device,
    list_channels_for_user,
};
pub use devices::{
    delete_device, get_device, list_devices_for_admin, list_user_devices, rename_user_device,
    revoke_user_device,
};
pub use enrollment::{create_enrollment_code, enroll_device};
pub use issuer_tokens::{
    create_issuer_token, list_issuer_tokens_for_admin, move_issuer_token, replace_issuer_token,
    restore_issuer_token, revoke_issuer_token,
};
pub use panel::{panel_cards, panel_setup, CardPage, CardQuery, Setup};
pub use refused::{prune_refused, record_refused_card, RefusedCard};
pub use subscriptions::{
    clear_channel, set_membership, set_subscription, update_device_preferences,
    update_notification_preferences, update_push_token,
};
pub use users::{
    create_user, delete_user, get_user, is_owner, list_user_subscriptions_for_admin,
    list_users_for_admin, owner, update_user, update_user_subscriptions_for_admin,
};

pub use connection::connect;
pub(crate) use connection::create_private_dir_all;
pub use requests::{
    cancel_request, create_request, expire_due_requests, get_request, list_requests_for_device,
    prune_retention, record_decision, request_created_by_issuer_token_id,
    request_delivery_eligible, request_for_user, request_visible_to_user, waiting_count,
    CreateRequestMetadata, DecisionSubmission, ListRequestsForDevice,
};

pub const DEFAULT_USER_ID: &str = "owner";

pub fn now_string() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
