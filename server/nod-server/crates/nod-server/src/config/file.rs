use std::{fs, path::Path};

use anyhow::Context;
use serde::Deserialize;

use super::{ApnsDirectConfig, Config, NotificationsConfig};

pub(super) fn load_server_config(path: impl AsRef<Path>) -> anyhow::Result<Config> {
    let path = path.as_ref();
    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read config file {}", path.display()))?;
    server_from_toml(&raw)
        .with_context(|| format!("failed to parse config file {}", path.display()))
}

fn server_from_toml(raw: &str) -> anyhow::Result<Config> {
    let file_config = toml::from_str::<ServerConfigFile>(raw)?;
    file_config.into_config()
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ServerConfigFile {
    bind: Option<String>,
    database_url: Option<String>,
    data_dir: Option<std::path::PathBuf>,
    retention_days: Option<i64>,
    public_url: Option<String>,
    #[serde(default)]
    notifications: NotificationsConfigFile,
}

impl ServerConfigFile {
    fn into_config(self) -> anyhow::Result<Config> {
        let mut config = Config::without_secrets();
        if let Some(bind) = self.bind {
            config.bind = bind;
        }
        if let Some(database_url) = self.database_url {
            config.database_url = database_url;
        }
        if let Some(data_dir) = self.data_dir {
            config.data_dir = data_dir;
        }
        if let Some(retention_days) = self.retention_days {
            config.retention_days = retention_days;
        }
        config.public_url = self
            .public_url
            .map(|url| url.trim_end_matches('/').to_string());
        config.notifications = self.notifications.into_config();
        Ok(config)
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct NotificationsConfigFile {
    #[serde(default)]
    apns_direct: ApnsDirectConfigFile,
}

impl NotificationsConfigFile {
    fn into_config(self) -> NotificationsConfig {
        NotificationsConfig {
            apns_direct: self.apns_direct.into_config(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApnsDirectConfigFile {
    bundle_id: Option<String>,
    team_id: Option<String>,
    key_id: Option<String>,
    private_key_path: Option<std::path::PathBuf>,
    environment: Option<String>,
}

impl ApnsDirectConfigFile {
    fn into_config(self) -> ApnsDirectConfig {
        ApnsDirectConfig {
            bundle_id: self.bundle_id,
            team_id: self.team_id,
            key_id: self.key_id,
            private_key_path: self.private_key_path,
            environment: self.environment,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn server_config_file_accepts_only_non_secret_settings() {
        let config = server_from_toml(
            r#"
            bind = "0.0.0.0:8767"
            database_url = "sqlite:///data/nod.sqlite"
            data_dir = "/data"
            retention_days = 30

            [notifications.apns_direct]
            bundle_id = "com.example.Nod"
            team_id = "TEAMID"
            key_id = "KEYID"
            private_key_path = "/secrets/apns.p8"

            "#,
        )
        .unwrap();

        assert_eq!(config.bind, "0.0.0.0:8767");
        assert_eq!(config.database_url, "sqlite:///data/nod.sqlite");
        assert_eq!(config.data_dir, std::path::PathBuf::from("/data"));
        assert_eq!(config.retention_days, 30);
        assert!(config.notifications.apns_direct.enabled());
        assert_eq!(config.admin_token(), "");
    }

    #[test]
    fn server_config_file_rejects_secrets() {
        let err = server_from_toml(
            r#"
            admin_token = "do-not-put-this-here"
            "#,
        )
        .unwrap_err()
        .to_string();

        assert!(err.contains("unknown field"));
    }
}
