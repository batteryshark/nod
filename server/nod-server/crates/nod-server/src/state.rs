use std::sync::Arc;

use sqlx::SqlitePool;
use tokio::time::{interval, Duration};

use crate::{
    audit::AuditLogger,
    config::Config,
    db,
    models::{NotificationDelivery, NotificationDeliveryMode},
    passkey::Challenges,
    push::Push,
    sync::{self, SyncSender},
};

#[derive(Clone)]
pub struct AppState {
    pub(crate) config: Arc<Config>,
    pub(crate) pool: SqlitePool,
    pub(crate) audit: AuditLogger,
    pub(crate) sync: SyncSender,
    pub(crate) push: Push,
    pub(crate) challenges: Challenges,
}

impl AppState {
    pub async fn new(config: Config) -> anyhow::Result<Self> {
        let pool = db::connect(&config).await?;
        let audit = AuditLogger::new(config.data_dir.clone()).await?;
        let push = Push::from_config(&config.notifications)?;
        let state = Self {
            config: Arc::new(config),
            pool,
            audit,
            sync: sync::sender(),
            push,
            challenges: Challenges::default(),
        };
        state.spawn_maintenance();
        crate::services::push_delivery::spawn_worker(state.clone());
        crate::services::push_delivery::spawn_badges(state.clone());
        Ok(state)
    }

    pub(crate) fn delivery_for_device(
        &self,
        device: &crate::models::Device,
    ) -> NotificationDelivery {
        NotificationDelivery {
            mode: if self.push.reaches(device) {
                NotificationDeliveryMode::Push
            } else {
                NotificationDeliveryMode::Websocket
            },
        }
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

                if let Err(err) = db::prune_refused(&state.pool, state.config.retention_days).await
                {
                    tracing::error!(error = %err, "failed to prune refused cards");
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
