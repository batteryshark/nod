use std::sync::Arc;

use reqwest::Client;
use sqlx::SqlitePool;
use tokio::time::{interval, Duration};

use crate::{
    audit::AuditLogger,
    config::Config,
    db,
    models::NotificationDelivery,
    push::{build_push_registry, notification_delivery_for_route, PushRegistry, PushRoute},
    sync::{self, SyncSender},
};

#[derive(Clone)]
pub struct AppState {
    pub(crate) publisher_health: crate::services::lifecycle_publish::PublisherHealth,
    pub(crate) config: Arc<Config>,
    pub(crate) pool: SqlitePool,
    // SQLite has one writer. Queue competing request transactions here instead
    // of making pool workers sleep and retry BEGIN IMMEDIATE against each other.
    pub(crate) request_writer: Arc<tokio::sync::Mutex<()>>,
    pub(crate) audit: AuditLogger,
    pub(crate) sync: SyncSender,
    pub(crate) push: PushRegistry,
    pub(crate) notification_delivery: NotificationDelivery,
    pub(crate) push_route: Option<PushRoute>,
    pub(crate) http: Client,
}

impl AppState {
    pub async fn new(config: Config) -> anyhow::Result<Self> {
        let pool = db::connect(&config).await?;
        let audit = AuditLogger::new(config.data_dir.clone()).await?;
        let built_push = build_push_registry(&config.notifications)?;
        let notification_delivery = notification_delivery_for_route(built_push.route);
        let state = Self {
            publisher_health: Default::default(),
            config: Arc::new(config),
            pool,
            request_writer: Default::default(),
            audit,
            sync: sync::sender(),
            push: built_push.registry,
            notification_delivery,
            push_route: built_push.route,
            http: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(10))
                .build()?,
        };
        state.spawn_maintenance();
        crate::services::push_delivery::spawn_worker(state.clone());
        crate::services::lifecycle_publish::spawn_worker(state.clone());
        crate::services::callback_delivery::spawn_worker(state.clone());
        Ok(state)
    }

    pub(crate) fn delivery_for_device(
        &self,
        device: &crate::models::Device,
    ) -> NotificationDelivery {
        let eligible = self.push.has_route(device)
            && device
                .push_token
                .as_deref()
                .is_some_and(|token| !token.trim().is_empty());
        notification_delivery_for_route(if eligible { self.push_route } else { None })
    }

    fn spawn_maintenance(&self) {
        let state = self.clone();
        tokio::spawn(async move {
            let mut tick = interval(Duration::from_secs(30));
            loop {
                tick.tick().await;
                match db::expire_due_requests(&state.pool).await {
                    Ok(expired_requests) => {
                        for request in expired_requests {
                            let _ = state.sync.send(sync::request("expired", &request));
                            state.audit.record("request.expired", &request).await;
                        }
                    }
                    Err(err) => tracing::error!(error = %err, "failed to expire due requests"),
                }

                match db::prune_retention(&state.pool, state.config.retention_days).await {
                    Ok(count) if count > 0 => tracing::info!(count, "pruned old requests"),
                    Ok(_) => {}
                    Err(err) => tracing::error!(error = %err, "failed to prune old requests"),
                }
            }
        });
    }
}
