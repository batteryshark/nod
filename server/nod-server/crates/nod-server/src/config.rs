use std::{fmt, path::PathBuf};

use anyhow::{bail, Context};

mod environment;
mod file;

/// Shorter admin tokens are accepted but warned about at startup.
pub const MIN_RECOMMENDED_ADMIN_TOKEN_LEN: usize = 24;

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: String,
    pub database_url: String,
    pub data_dir: PathBuf,
    pub retention_days: i64,
    /// Where phones and senders reach Nod, when that is not the address the
    /// admin page is on. Pairing links use it.
    pub public_url: Option<String>,
    pub notifications: NotificationsConfig,
    secrets: ServerSecrets,
}

impl Config {
    pub fn load() -> anyhow::Result<Self> {
        let mut config = match environment::optional_env("NOD_CONFIG") {
            Some(path) => file::load_server_config(path)?,
            None => Self::without_secrets(),
        };
        environment::apply_server_env(&mut config)?;
        config.validate()?;
        Ok(config)
    }

    pub fn with_admin_token(admin_token: impl Into<String>) -> Self {
        let mut config = Self::without_secrets();
        config.secrets.set_admin_token(admin_token);
        config
    }

    pub fn admin_token(&self) -> &str {
        self.secrets.admin_token()
    }

    fn without_secrets() -> Self {
        Self {
            bind: default_bind(),
            database_url: default_database_url(),
            data_dir: default_data_dir(),
            retention_days: default_retention_days(),
            public_url: None,
            notifications: NotificationsConfig::default(),
            secrets: ServerSecrets::empty(),
        }
    }

    fn validate(&self) -> anyhow::Result<()> {
        if self.admin_token().trim().is_empty() {
            bail!("NOD_ADMIN_TOKEN or NOD_ADMIN_TOKEN_FILE is required");
        }
        // Not enforced: existing installs may run with a short token, and
        // the login path throttles failures. Make it visible at startup.
        if self.admin_token().trim().len() < MIN_RECOMMENDED_ADMIN_TOKEN_LEN {
            tracing::warn!(
                minimum = MIN_RECOMMENDED_ADMIN_TOKEN_LEN,
                "admin token is shorter than recommended; generate one with `openssl rand -base64 32`"
            );
        }
        if self.retention_days < 1 {
            bail!("retention_days must be at least 1");
        }
        if let Some(public_url) = &self.public_url {
            let url = url::Url::parse(public_url).context("public_url must be a URL")?;
            if !matches!(url.scheme(), "http" | "https") {
                bail!("public_url must start with http:// or https://");
            }
        }
        self.notifications.apns_direct.validate()?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct NotificationsConfig {
    pub apns_direct: ApnsDirectConfig,
}

/// The Apple key the server signs its own pushes with.
#[derive(Clone, Default)]
pub struct ApnsDirectConfig {
    pub bundle_id: Option<String>,
    pub team_id: Option<String>,
    pub key_id: Option<String>,
    pub private_key_path: Option<PathBuf>,
    pub environment: Option<String>,
}

impl ApnsDirectConfig {
    /// True when every credential needed to push to Apple in-process is present.
    pub fn enabled(&self) -> bool {
        has_text(self.bundle_id.as_deref())
            && has_text(self.team_id.as_deref())
            && has_text(self.key_id.as_deref())
            && path_configured(&self.private_key_path)
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        if !self.any_configured() {
            return Ok(());
        }
        if !has_text(self.bundle_id.as_deref()) {
            bail!("notifications.apns_direct.bundle_id or NOD_APNS_DIRECT_BUNDLE_ID is required");
        }
        if !has_text(self.team_id.as_deref()) {
            bail!("notifications.apns_direct.team_id or NOD_APNS_DIRECT_TEAM_ID is required");
        }
        if !has_text(self.key_id.as_deref()) {
            bail!("notifications.apns_direct.key_id or NOD_APNS_DIRECT_KEY_ID is required");
        }
        if !path_configured(&self.private_key_path) {
            bail!("notifications.apns_direct.private_key_path or NOD_APNS_DIRECT_PRIVATE_KEY_PATH is required");
        }
        Ok(())
    }

    fn any_configured(&self) -> bool {
        has_text(self.bundle_id.as_deref())
            || has_text(self.team_id.as_deref())
            || has_text(self.key_id.as_deref())
            || path_configured(&self.private_key_path)
            || has_text(self.environment.as_deref())
    }
}

impl fmt::Debug for ApnsDirectConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Redact Apple account identifiers so incidental Debug logging cannot expose them.
        formatter
            .debug_struct("ApnsDirectConfig")
            .field("bundle_id", &self.bundle_id)
            .field("team_id_configured", &has_text(self.team_id.as_deref()))
            .field("key_id_configured", &has_text(self.key_id.as_deref()))
            .field("private_key_path", &self.private_key_path)
            .field("environment", &self.environment)
            .finish()
    }
}

#[derive(Clone, Default)]
struct ServerSecrets {
    admin_token: String,
}

impl ServerSecrets {
    fn empty() -> Self {
        Self::default()
    }

    fn admin_token(&self) -> &str {
        &self.admin_token
    }

    fn set_admin_token(&mut self, admin_token: impl Into<String>) {
        self.admin_token = admin_token.into();
    }
}

impl fmt::Debug for ServerSecrets {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ServerSecrets")
            .field("admin_token_configured", &has_text(Some(&self.admin_token)))
            .finish()
    }
}

fn has_text(value: Option<&str>) -> bool {
    value.is_some_and(|value| !value.trim().is_empty())
}

fn path_configured(path: &Option<PathBuf>) -> bool {
    path.as_ref()
        .is_some_and(|path| !path.as_os_str().is_empty())
}

fn default_bind() -> String {
    "127.0.0.1:8767".to_string()
}

fn default_database_url() -> String {
    "sqlite://.nod/nod.sqlite".to_string()
}

fn default_data_dir() -> PathBuf {
    PathBuf::from(".nod")
}

fn default_retention_days() -> i64 {
    90
}
