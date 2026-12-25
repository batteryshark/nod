use std::sync::Arc;

use async_trait::async_trait;

use crate::{
    config::NotificationsConfig,
    models::{DecisionRequest, Device, DevicePlatform, NotificationDeliveryMode},
};

mod apns;

pub(crate) const APPLE_APNS_PROVIDER_ID: &str = "apple_apns";

// async_trait adds must_use to an already must-use Future; retain the generated API.
#[allow(clippy::double_must_use)]
#[async_trait]
pub(crate) trait PushProvider: Send + Sync {
    /// The one app this provider may push to.
    fn bundle_id(&self) -> &str;

    /// `waiting` is the number on the app's icon: only the open app or an alert can change it.
    async fn push_request(
        &self,
        device: &Device,
        request: &DecisionRequest,
        waiting: i64,
    ) -> anyhow::Result<()>;

    /// Changes the number and nothing else, when a card was handled somewhere else.
    async fn push_badge(&self, device: &Device, waiting: i64) -> anyhow::Result<()>;
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub(crate) struct DeliveryFailure {
    pub message: String,
    pub retryable: bool,
    pub invalid_token: bool,
}

/// Push to Apple, or nothing when no APNs key is configured. A device push
/// cannot reach gets its updates over the WebSocket while the app is open.
#[derive(Clone, Default)]
pub(crate) struct Push(Option<Arc<dyn PushProvider>>);

impl Push {
    pub fn from_config(config: &NotificationsConfig) -> anyhow::Result<Self> {
        if !config.apns_direct.enabled() {
            return Ok(Self(None));
        }
        Ok(Self::new(Arc::new(apns::ApplePush::new(
            &config.apns_direct,
        )?)))
    }

    pub fn new(provider: Arc<dyn PushProvider>) -> Self {
        Self(Some(provider))
    }

    pub fn mode(&self) -> NotificationDeliveryMode {
        if self.0.is_some() {
            NotificationDeliveryMode::Push
        } else {
            NotificationDeliveryMode::Websocket
        }
    }

    pub fn reaches(&self, device: &Device) -> bool {
        self.provider_for(device).is_some()
    }

    pub async fn send(
        &self,
        device: &Device,
        request: &DecisionRequest,
        waiting: i64,
    ) -> anyhow::Result<()> {
        match self.provider_for(device) {
            Some(provider) => provider.push_request(device, request, waiting).await,
            None => anyhow::bail!("push cannot reach this device"),
        }
    }

    pub async fn send_badge(&self, device: &Device, waiting: i64) -> anyhow::Result<()> {
        match self.provider_for(device) {
            Some(provider) => provider.push_badge(device, waiting).await,
            None => Ok(()),
        }
    }

    fn provider_for(&self, device: &Device) -> Option<&dyn PushProvider> {
        let provider = self.0.as_deref()?;
        let registered = matches!(
            device.platform,
            DevicePlatform::Ios | DevicePlatform::Watchos
        ) && device.push_provider.as_deref() == Some(APPLE_APNS_PROVIDER_ID)
            && device.native_app_id.as_deref() == Some(provider.bundle_id())
            && device
                .push_token
                .as_deref()
                .is_some_and(|token| !token.trim().is_empty());
        registered.then_some(provider)
    }
}
