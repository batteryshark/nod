use serde_json::json;

use crate::{
    db,
    error::ApiError,
    models::{
        Device, EnrollDeviceRequest, EnrollDeviceResponse, NotificationDelivery,
        UpdateDevicePreferencesRequest, UpdatePushTokenRequest, UpdateSubscriptionRequest,
        UpdateUserDeviceRequest, UserDevice,
    },
    state::AppState,
    sync,
};

pub(crate) async fn enroll(
    state: &AppState,
    request: EnrollDeviceRequest,
) -> Result<EnrollDeviceResponse, ApiError> {
    let mut response = db::enroll_device(
        &state.pool,
        request,
        NotificationDelivery {
            mode: state.push.mode(),
        },
    )
    .await?;
    response.notification_delivery =
        state.delivery_for_device(&db::get_device(&state.pool, &response.device_id).await?);
    state
        .audit
        .record(
            "device.enrolled",
            &json!({ "device_id": response.device_id, "user_id": response.user_id }),
        )
        .await;
    let _ = state.sync.send(sync::targeted_envelope(
        "device_enrolled",
        json!({ "device_id": &response.device_id, "user_id": &response.user_id }),
        vec![response.user_id.clone()],
    ));
    Ok(response)
}

pub(crate) async fn rename_user_device(
    state: &AppState,
    current_device: &Device,
    device_id: &str,
    request: UpdateUserDeviceRequest,
) -> Result<UserDevice, ApiError> {
    let updated = db::rename_user_device(
        &state.pool,
        &current_device.user_id,
        device_id,
        &current_device.id,
        request,
    )
    .await?;
    state
        .audit
        .record(
            "device.renamed",
            &json!({ "device_id": &updated.id, "user_id": &updated.user_id }),
        )
        .await;
    let _ = state.sync.send(sync::targeted_envelope(
        "device_updated",
        json!({ "device": &updated }),
        vec![current_device.user_id.clone()],
    ));
    Ok(updated)
}

pub(crate) async fn revoke_user_device(
    state: &AppState,
    current_device: &Device,
    device_id: &str,
) -> Result<(), ApiError> {
    db::revoke_user_device(&state.pool, &current_device.user_id, device_id).await?;
    state
        .audit
        .record(
            "device.revoked",
            &json!({ "device_id": device_id, "user_id": &current_device.user_id }),
        )
        .await;
    let _ = state.sync.send(sync::targeted_envelope(
        "device_revoked",
        json!({ "device_id": device_id, "user_id": &current_device.user_id }),
        vec![current_device.user_id.clone()],
    ));
    Ok(())
}

pub(crate) async fn update_push_token(
    state: &AppState,
    device: &Device,
    request: UpdatePushTokenRequest,
) -> Result<(), ApiError> {
    let provider = request.provider.clone();
    let native_app_id = request.native_app_id.clone();
    db::update_push_token(&state.pool, &device.id, request).await?;
    let _ = state.sync.send(sync::targeted_envelope(
        "device_push_updated",
        json!({"device_id":device.id}),
        vec![device.user_id.clone()],
    ));
    state
        .audit
        .record(
            "device.push_token_updated",
            &json!({
                "device_id": device.id,
                "provider": provider,
                "native_app_id": native_app_id
            }),
        )
        .await;
    Ok(())
}

pub(crate) async fn update_preferences(
    state: &AppState,
    device: &Device,
    request: UpdateDevicePreferencesRequest,
) -> Result<(), ApiError> {
    db::update_device_preferences(&state.pool, &device.id, request).await?;
    state
        .audit
        .record(
            "device.preferences_updated",
            &json!({ "device_id": device.id }),
        )
        .await;
    Ok(())
}

pub(crate) async fn update_subscription(
    state: &AppState,
    device: &Device,
    channel_id: &str,
    request: UpdateSubscriptionRequest,
) -> Result<(), ApiError> {
    db::set_subscription(&state.pool, &device.id, channel_id, request.subscribed).await?;
    let envelope = sync::targeted_envelope(
        "subscription_updated",
        json!({ "device_id": device.id, "channel_id": channel_id, "subscribed": request.subscribed }),
        vec![device.user_id.clone()],
    );
    let _ = state.sync.send(envelope);
    Ok(())
}

pub(crate) async fn clear_channel(
    state: &AppState,
    device: &Device,
    channel_id: &str,
) -> Result<(), ApiError> {
    db::clear_channel(&state.pool, &device.id, channel_id).await?;
    state
        .audit
        .record(
            "channel.cleared",
            &json!({ "device_id": device.id, "channel_id": channel_id }),
        )
        .await;
    let _ = state.sync.send(sync::targeted_envelope(
        "cleared",
        json!({ "device_id": device.id, "channel_id": channel_id }),
        vec![device.user_id.clone()],
    ));
    Ok(())
}
