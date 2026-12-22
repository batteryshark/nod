use std::{path::Path, str::FromStr};

use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
    Row, SqlitePool,
};
use url::Url;

use crate::config::Config;

pub async fn connect(config: &Config) -> anyhow::Result<SqlitePool> {
    create_private_dir_all(&config.data_dir)?;
    ensure_sqlite_parent(&config.database_url)?;

    let options = SqliteConnectOptions::from_str(&config.database_url)?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(10)
        .connect_with(options)
        .await?;
    create_greenfield_schema(&pool).await?;
    Ok(pool)
}

async fn create_greenfield_schema(pool: &SqlitePool) -> anyhow::Result<()> {
    // Greenfield installs apply one idempotent schema instead of ordering historical migrations.
    sqlx::raw_sql(include_str!("schema.sql"))
        .execute(pool)
        .await?;
    migrate_existing_databases(pool).await?;
    seed_defaults(pool).await?;
    Ok(())
}

async fn migrate_existing_databases(pool: &SqlitePool) -> anyhow::Result<()> {
    // Additive migrations preserve installed enrollments and the original v1
    // request snapshots. The random salt is never included in device views.
    for (table, column, definition) in [
        ("requests", "answer_field_json", "TEXT"),
        ("requests", "card", "TEXT"),
        ("request_options", "description", "TEXT"),
        ("push_deliveries", "lease_until", "INTEGER"),
        (
            "push_deliveries",
            "claim_generation",
            "INTEGER NOT NULL DEFAULT 0",
        ),
        ("users", "deleted_at", "TEXT"),
        ("issuer_tokens", "channel_id", "TEXT"),
        ("issuer_tokens", "last_used_at", "TEXT"),
        ("devices", "revoked_at", "TEXT"),
        (
            "devices",
            "notification_preferences_json",
            "TEXT NOT NULL DEFAULT '{}'",
        ),
        ("requests", "recipient_salt", "TEXT NOT NULL DEFAULT ''"),
        (
            "requests",
            "explicit_recipients",
            "INTEGER NOT NULL DEFAULT 0",
        ),
    ] {
        let rows = sqlx::query(&format!("PRAGMA table_info({table})"))
            .fetch_all(pool)
            .await?;
        if !rows
            .iter()
            .any(|row| row.get::<String, _>("name") == column)
        {
            sqlx::query(&format!(
                "ALTER TABLE {table} ADD COLUMN {column} {definition}"
            ))
            .execute(pool)
            .await?;
        }
    }
    sqlx::query(
        "UPDATE requests SET recipient_salt = lower(hex(randomblob(32))) WHERE recipient_salt = ''",
    )
    .execute(pool)
    .await?;
    retire_devices_with_old_signing_keys(pool).await?;
    bind_single_channel_tokens(pool).await?;
    let mut connection = pool.acquire().await?;
    let waiting: Vec<String> =
        sqlx::query_scalar("SELECT id FROM requests WHERE status = 'pending' AND card IS NULL")
            .fetch_all(&mut *connection)
            .await?;
    for id in waiting {
        crate::db::requests::write_card(&mut connection, &id).await?;
    }
    Ok(())
}

/// A token that could already send to only one channel becomes that channel's
/// token. Scopes for channels that no longer exist count for nothing. Any other
/// token keeps its scopes until the owner picks its channel.
async fn bind_single_channel_tokens(pool: &SqlitePool) -> anyhow::Result<()> {
    let channels: Vec<String> = sqlx::query_scalar("SELECT id FROM channels")
        .fetch_all(pool)
        .await?;
    for row in sqlx::query(
        "SELECT id, scopes_json FROM issuer_tokens WHERE channel_id IS NULL AND revoked_at IS NULL",
    )
    .fetch_all(pool)
    .await?
    {
        let scopes: Vec<String> = serde_json::from_str(row.get("scopes_json"))?;
        let parsed: Option<Vec<(&str, &str)>> = scopes
            .iter()
            .map(|scope| scope.strip_prefix("requests:")?.split_once(':'))
            .collect();
        let live: Vec<(&str, &str)> = parsed
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, channel)| channels.iter().any(|id| id == channel))
            .collect();
        let sends = live
            .iter()
            .any(|(operation, _)| matches!(*operation, "write" | "*"));
        if sends && live.iter().all(|(_, channel)| *channel == live[0].1) {
            sqlx::query("UPDATE issuer_tokens SET channel_id = ? WHERE id = ?")
                .bind(live[0].1)
                .bind(row.get::<String, _>("id"))
                .execute(pool)
                .await?;
        }
    }
    Ok(())
}

/// A device enrolled under a retired signing algorithm can no longer produce a
/// decision the server accepts. Revoke it so its client is sent back to
/// enrollment, where it registers a current key. The row and everything it
/// signed stay in place.
async fn retire_devices_with_old_signing_keys(pool: &SqlitePool) -> anyhow::Result<()> {
    let retired = sqlx::query(
        "UPDATE devices SET revoked_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), push_token = NULL \
         WHERE revoked_at IS NULL AND signing_key_algorithm IS NOT ?",
    )
    .bind(crate::signing::DEFAULT_ALGORITHM)
    .execute(pool)
    .await?
    .rows_affected();
    if retired > 0 {
        tracing::warn!(
            retired,
            algorithm = crate::signing::DEFAULT_ALGORITHM,
            "revoked devices enrolled with a retired signing algorithm; re-enroll them"
        );
    }
    Ok(())
}

async fn seed_defaults(pool: &SqlitePool) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT OR IGNORE INTO channels (id, name, emoji, created_at) VALUES ('default', 'Default', '🔔', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
    )
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        INSERT OR IGNORE INTO users (id, name, created_at, updated_at)
        VALUES (
            'owner',
            'Owner',
            strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
            strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
        )
        "#,
    )
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        INSERT OR IGNORE INTO user_channel_subscriptions (user_id, channel_id, subscribed, updated_at)
        VALUES ('owner', 'default', 1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        "#,
    )
    .execute(pool)
    .await?;
    Ok(())
}

fn ensure_sqlite_parent(database_url: &str) -> anyhow::Result<()> {
    if database_url == "sqlite::memory:" || database_url.contains("mode=memory") {
        return Ok(());
    }
    if let Some(path) = database_url.strip_prefix("sqlite://") {
        let path = path.split('?').next().unwrap_or(path);
        if let Some(parent) = Path::new(path).parent() {
            if !parent.as_os_str().is_empty() {
                create_private_dir_all(parent)?;
            }
        }
    } else if let Ok(url) = Url::parse(database_url) {
        if url.scheme() == "sqlite" {
            if let Some(path) = url.path().strip_prefix('/') {
                if let Some(parent) = Path::new(path).parent() {
                    if !parent.as_os_str().is_empty() {
                        create_private_dir_all(parent)?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Create a directory (and missing parents) readable only by the server's
/// user. The database, its WAL, and the audit log live under it, so the
/// process umask must not decide who can read enrolled device records.
/// Existing directories are left as they are.
pub(crate) fn create_private_dir_all(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn additive_upgrade_preserves_installed_enrollment_and_stable_commitment_salt() {
        let directory = tempfile::tempdir().unwrap();
        let mut config = Config::with_admin_token("test-admin");
        config.data_dir = directory.path().join("data");
        config.database_url = format!("sqlite://{}", directory.path().join("old.sqlite").display());
        let options = SqliteConnectOptions::from_str(&config.database_url)
            .unwrap()
            .create_if_missing(true);
        let old = SqlitePool::connect_with(options).await.unwrap();
        let previous_schema = include_str!("schema.sql")
            .replace(
                "    updated_at TEXT NOT NULL,\n    deleted_at TEXT",
                "    updated_at TEXT NOT NULL",
            )
            .replace("    revoked_at TEXT,\n", "")
            .replace(
                "    notification_preferences_json TEXT NOT NULL DEFAULT '{}',\n",
                "",
            )
            .replace("    recipient_salt TEXT NOT NULL DEFAULT '',\n", "")
            .replace("(id),\n    card TEXT\n", "(id)\n")
            .replace("    description TEXT,\n", "")
            .replace("    explicit_recipients INTEGER NOT NULL DEFAULT 0,\n", "");
        sqlx::raw_sql(&previous_schema).execute(&old).await.unwrap();
        seed_defaults(&old).await.unwrap();
        sqlx::query("INSERT INTO devices(id,user_id,name,platform,token_hash,signing_public_key,last_seen_at,created_at) VALUES('installed','owner','Phone','ios','preserved-token-hash','preserved-public-key','2026-09-01T00:00:00.000Z','2026-09-01T00:00:00.000Z')")
            .execute(&old).await.unwrap();
        sqlx::query("INSERT INTO requests(id,channel_id,title,summary,body_markdown,fields_json,links_json,status,created_at,updated_at) VALUES('old-request','default','Old','','','[]','[]','pending','2026-09-01T00:00:00.000Z','2026-09-01T00:00:00.000Z')")
            .execute(&old).await.unwrap();
        sqlx::query("INSERT INTO devices(id,user_id,name,platform,token_hash,signing_key_algorithm,signing_public_key,last_seen_at,created_at) VALUES('current','owner','Mac','macos','current-token-hash',?,'current-public-key','2026-09-01T00:00:00.000Z','2026-09-01T00:00:00.000Z')")
            .bind(crate::signing::DEFAULT_ALGORITHM).execute(&old).await.unwrap();
        old.close().await;
        let upgraded = connect(&config).await.unwrap();
        // The row survives, but a device without a current signing key is
        // revoked: it must enroll again to register one.
        let device: (String, String, Option<String>) = sqlx::query_as(
            "SELECT token_hash,signing_public_key,revoked_at FROM devices WHERE id='installed'",
        )
        .fetch_one(&upgraded)
        .await
        .unwrap();
        assert_eq!(
            (device.0.as_str(), device.1.as_str(), device.2.is_some()),
            ("preserved-token-hash", "preserved-public-key", true)
        );
        let current: Option<String> =
            sqlx::query_scalar("SELECT revoked_at FROM devices WHERE id='current'")
                .fetch_one(&upgraded)
                .await
                .unwrap();
        assert_eq!(current, None);
        let salt: String =
            sqlx::query_scalar("SELECT recipient_salt FROM requests WHERE id='old-request'")
                .fetch_one(&upgraded)
                .await
                .unwrap();
        assert_eq!(salt.len(), 64);
        // A card that was waiting can be signed after the upgrade.
        let card: String = sqlx::query_scalar("SELECT card FROM requests WHERE id='old-request'")
            .fetch_one(&upgraded)
            .await
            .unwrap();
        assert!(card.contains(r#""title":"Old""#));
        migrate_existing_databases(&upgraded).await.unwrap();
        let retained: String =
            sqlx::query_scalar("SELECT recipient_salt FROM requests WHERE id='old-request'")
                .fetch_one(&upgraded)
                .await
                .unwrap();
        assert_eq!(retained, salt);
    }

    #[tokio::test]
    async fn only_a_token_that_already_sent_to_one_channel_is_bound_to_it() {
        let directory = tempfile::tempdir().unwrap();
        let mut config = Config::with_admin_token("test-admin");
        config.data_dir = directory.path().to_path_buf();
        config.database_url = format!("sqlite://{}", directory.path().join("nod.sqlite").display());
        let pool = connect(&config).await.unwrap();
        let cases = [
            (
                "one",
                r#"["requests:write:default","requests:read:default"]"#,
                true,
            ),
            ("star", r#"["requests:*:default"]"#, true),
            ("any", r#"["requests:write","requests:read"]"#, false),
            ("reader", r#"["requests:read:default"]"#, false),
            // Folded into "default" when its own channel was deleted.
            (
                "folded",
                r#"["requests:write:gone","requests:read:gone","requests:write:default"]"#,
                true,
            ),
            (
                "both",
                r#"["requests:write:default","requests:write:other"]"#,
                false,
            ),
            (
                "mixed",
                r#"["requests:write:default","requests:read:other"]"#,
                false,
            ),
            ("gone", r#"["requests:write:deleted-channel"]"#, false),
        ];
        sqlx::query("INSERT INTO channels(id,name,created_at) VALUES('other','Other','2026-01-01T00:00:00.000Z')")
            .execute(&pool)
            .await
            .unwrap();
        for (id, scopes, _) in cases {
            sqlx::query("INSERT INTO issuer_tokens(id,name,token_hash,scopes_json,created_at) VALUES(?,?,?,?,'2026-01-01T00:00:00.000Z')")
                .bind(id).bind(id).bind(id).bind(scopes).execute(&pool).await.unwrap();
        }
        migrate_existing_databases(&pool).await.unwrap();
        for (id, _, bound) in cases {
            let channel: Option<String> =
                sqlx::query_scalar("SELECT channel_id FROM issuer_tokens WHERE id = ?")
                    .bind(id)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(channel.is_some(), bound, "{id}");
        }
    }
}
