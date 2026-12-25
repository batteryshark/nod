//! Sends alerts to Apple's push service with the server's own APNs key.

use std::{
    fs,
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use async_trait::async_trait;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use reqwest::Client;
use serde_json::{json, Value};

use super::{DeliveryFailure, PushProvider};
use crate::{
    config::ApnsDirectConfig,
    models::{DecisionRequest, Device},
};

const MAX_PAYLOAD_BYTES: usize = 4096;

// Apple rejects a provider token that is refreshed more than once every 20
// minutes (`TooManyProviderTokenUpdates`) and one that is older than 60 minutes
// (`ExpiredProviderToken`), so one token is reused well inside that window.
const TOKEN_REFRESH_AFTER_SECS: u64 = 50 * 60;

/// Every push opens the app to review. Lock-screen approve and reject actions
/// would let a device sign a card whose real content the user never saw,
/// because the push text is not bound to the request digest.
const CATEGORY: &str = "NOD_DEFAULT";

pub(super) struct ApplePush {
    client: Client,
    endpoint: String,
    bundle_id: String,
    team_id: String,
    key_id: String,
    key: EncodingKey,
    token: Mutex<Option<ProviderToken>>,
}

struct ProviderToken {
    jwt: String,
    issued_at: u64,
}

impl ApplePush {
    pub fn new(config: &ApnsDirectConfig) -> anyhow::Result<Self> {
        let endpoint = match text(&config.environment).as_str() {
            "" | "production" => "https://api.push.apple.com",
            "sandbox" => "https://api.sandbox.push.apple.com",
            other => anyhow::bail!(
                "NOD_APNS_DIRECT_ENVIRONMENT must be production or sandbox, got {other:?}"
            ),
        };
        Self::with_endpoint(config, endpoint.to_string())
    }

    fn with_endpoint(config: &ApnsDirectConfig, endpoint: String) -> anyhow::Result<Self> {
        let key_path = config.private_key_path.clone().unwrap_or_default();
        let pem = fs::read(&key_path)
            .with_context(|| format!("failed to read the APNs key {}", key_path.display()))?;
        Ok(Self {
            client: Client::builder()
                .http2_adaptive_window(true)
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            endpoint,
            bundle_id: text(&config.bundle_id),
            team_id: text(&config.team_id),
            key_id: text(&config.key_id),
            key: EncodingKey::from_ec_pem(&pem).context("the APNs key is not a valid .p8 file")?,
            token: Mutex::new(None),
        })
    }

    fn provider_token(&self) -> anyhow::Result<String> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let mut cached = self
            .token
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(token) = cached.as_ref() {
            if now.saturating_sub(token.issued_at) < TOKEN_REFRESH_AFTER_SECS {
                return Ok(token.jwt.clone());
            }
        }
        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some(self.key_id.clone());
        let jwt = jsonwebtoken::encode(
            &header,
            &json!({ "iss": self.team_id, "iat": now }),
            &self.key,
        )?;
        *cached = Some(ProviderToken {
            jwt: jwt.clone(),
            issued_at: now,
        });
        Ok(jwt)
    }
}

#[async_trait]
impl PushProvider for ApplePush {
    fn bundle_id(&self) -> &str {
        &self.bundle_id
    }

    async fn push_request(
        &self,
        device: &Device,
        request: &DecisionRequest,
        waiting: i64,
    ) -> anyhow::Result<()> {
        self.post(device, &request.id, &payload(device, request, waiting))
            .await
    }

    async fn push_badge(&self, device: &Device, waiting: i64) -> anyhow::Result<()> {
        self.post(device, "badge", &json!({ "aps": { "badge": waiting } }))
            .await
    }
}

impl ApplePush {
    /// A phone that was offline gets only the newest push of each `collapse_id`.
    async fn post(
        &self,
        device: &Device,
        collapse_id: &str,
        payload: &Value,
    ) -> anyhow::Result<()> {
        let body = serde_json::to_vec(payload)?;
        if body.len() > MAX_PAYLOAD_BYTES {
            return Err(DeliveryFailure {
                message: format!("APNs payload exceeds {MAX_PAYLOAD_BYTES} bytes"),
                retryable: false,
                invalid_token: false,
            }
            .into());
        }
        let token = device.push_token.as_deref().unwrap_or_default().trim();
        let response = self
            .client
            .post(format!("{}/3/device/{token}", self.endpoint))
            .bearer_auth(self.provider_token()?)
            .header("apns-topic", &self.bundle_id)
            .header("apns-push-type", "alert")
            .header("apns-priority", "10")
            .header("apns-collapse-id", collapse_id)
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;
        let status = response.status();
        if !status.is_success() {
            let reason = rejection_reason(response).await;
            return Err(DeliveryFailure {
                message: format!("Apple APNs rejected push with {status}: {reason}"),
                retryable: status.is_server_error() || status.as_u16() == 429,
                invalid_token: matches!(reason.as_str(), "Unregistered" | "BadDeviceToken"),
            }
            .into());
        }
        tracing::info!(device_id = %device.id, collapse_id, "push accepted by Apple");
        Ok(())
    }
}

fn payload(device: &Device, request: &DecisionRequest, waiting: i64) -> Value {
    let mut wire = request.to_wire();
    if device.notification_preferences.hide_content {
        wire.notification = nod_proto::RequestNotification {
            redact: true,
            title: None,
            body: None,
        };
    }
    let preview = nod_proto::notification_preview(&wire);
    let mut aps = json!({
        "alert": { "title": preview.title, "body": preview.body },
        "thread-id": request.channel_id,
        "category": CATEGORY,
        "badge": waiting,
    });
    // A muted alert is one without a sound; it still shows.
    match device.notification_sound.trim() {
        "none" | "silent" => {}
        "" => aps["sound"] = json!("default"),
        sound => aps["sound"] = json!(sound),
    }
    json!({
        "aps": aps,
        "nod": {
            "request_id": request.id,
            "channel_id": request.channel_id,
            "device_id": device.id,
        }
    })
}

/// Apple's reason for a rejection. The body is a diagnostic, never read unbounded.
async fn rejection_reason(mut response: reqwest::Response) -> String {
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        body.extend_from_slice(&chunk);
        if body.len() > 4096 {
            break;
        }
    }
    serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|body| Some(body.get("reason")?.as_str()?.chars().take(160).collect()))
        .unwrap_or_else(|| "unknown rejection".to_string())
}

fn text(value: &Option<String>) -> String {
    value.as_deref().unwrap_or_default().trim().to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{
        extract::{Path, State},
        http::{HeaderMap, StatusCode},
        routing::post,
        Json, Router,
    };
    use chrono::Utc;
    use p256::pkcs8::{EncodePrivateKey, LineEnding};

    use super::*;
    use crate::{
        config::NotificationsConfig,
        models::{DecisionResolution, DevicePlatform, NotificationDeliveryMode, RequestStatus},
        push::Push,
    };

    const BUNDLE_ID: &str = "com.example.NodTests";
    type Received = Arc<Mutex<Vec<(HeaderMap, Value)>>>;

    fn device() -> Device {
        let now = Utc::now();
        Device {
            id: "device-1".to_string(),
            user_id: "owner".to_string(),
            name: "Phone".to_string(),
            platform: DevicePlatform::Ios,
            native_app_id: Some(BUNDLE_ID.to_string()),
            push_provider: Some("apple_apns".to_string()),
            push_token: Some("push-token".to_string()),
            signing_key_id: None,
            signing_key_algorithm: None,
            signing_public_key: None,
            notification_sound: "nod_ping.wav".to_string(),
            notification_preferences: Default::default(),
            last_seen_at: now,
            created_at: now,
        }
    }

    fn request() -> DecisionRequest {
        let now = Utc::now();
        DecisionRequest {
            answer_field: None,
            id: "request-1".to_string(),
            channel_id: "default".to_string(),
            recipients: vec!["owner".to_string()],
            decision_resolution: DecisionResolution::Shared,
            title: "Deploy".to_string(),
            summary: "Production deploy is waiting".to_string(),
            body_markdown: "secret details".to_string(),
            fields: vec![],
            links: vec![],
            image_url: None,
            notification: Default::default(),
            dedupe_key: None,
            expires_at: None,
            status: RequestStatus::Pending,
            created_at: now,
            updated_at: now,
            resolved_at: None,
            decision: None,
            user_decisions: vec![],
            callback_url: None,
            options: vec![],
            private_recipients: false,
            signing: None,
            card: None,
        }
    }

    fn config(dir: &tempfile::TempDir) -> ApnsDirectConfig {
        let path = dir.path().join("key.p8");
        let key = p256::SecretKey::random(&mut p256::elliptic_curve::rand_core::OsRng);
        fs::write(&path, key.to_pkcs8_pem(LineEnding::LF).unwrap()).unwrap();
        ApnsDirectConfig {
            bundle_id: Some(BUNDLE_ID.to_string()),
            team_id: Some("TEAMID".to_string()),
            key_id: Some("KEYID".to_string()),
            private_key_path: Some(path),
            environment: None,
        }
    }

    /// A stand-in for Apple that rejects according to the device token.
    async fn apple() -> (ApplePush, Received) {
        async fn answer(
            State(received): State<Received>,
            Path(token): Path<String>,
            headers: HeaderMap,
            Json(body): Json<Value>,
        ) -> (StatusCode, Json<Value>) {
            received.lock().unwrap().push((headers, body));
            let (status, reason) = match token.as_str() {
                "push-token" => return (StatusCode::OK, Json(json!({}))),
                "expired" => (StatusCode::GONE, "Unregistered".to_string()),
                "invalid" => (StatusCode::BAD_REQUEST, "BadDeviceToken".to_string()),
                "credentials" => (StatusCode::FORBIDDEN, "InvalidProviderToken".to_string()),
                "throttle" => (StatusCode::TOO_MANY_REQUESTS, "TooManyRequests".to_string()),
                _ => (StatusCode::INTERNAL_SERVER_ERROR, "x".repeat(100_000)),
            };
            (status, Json(json!({ "reason": reason })))
        }
        let received = Received::default();
        let app = Router::new()
            .route("/3/device/{token}", post(answer))
            .with_state(received.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let dir = tempfile::tempdir().unwrap();
        let provider =
            ApplePush::with_endpoint(&config(&dir), format!("http://{address}")).unwrap();
        (provider, received)
    }

    /// Alert text must stay unreadable to someone who records it now and has a quantum computer later.
    #[test]
    fn the_connection_to_apple_prefers_a_post_quantum_key_exchange() {
        let first = rustls::crypto::aws_lc_rs::default_provider().kx_groups[0].name();
        assert_eq!(first, rustls::NamedGroup::X25519MLKEM768);
    }

    #[tokio::test]
    async fn an_alert_carries_the_card_preview_and_ids_but_not_its_body() {
        let (provider, received) = apple().await;
        provider
            .push_request(&device(), &request(), 3)
            .await
            .unwrap();
        let (headers, body) = received.lock().unwrap().pop().unwrap();
        assert_eq!(headers["apns-topic"], BUNDLE_ID);
        assert_eq!(headers["apns-push-type"], "alert");
        assert_eq!(headers["apns-priority"], "10");
        assert_eq!(headers["apns-collapse-id"], "request-1");
        assert_eq!(
            body,
            json!({
                "aps": {
                    "alert": { "title": "Deploy", "body": "Production deploy is waiting" },
                    "thread-id": "default",
                    "category": "NOD_DEFAULT",
                    "badge": 3,
                    "sound": "nod_ping.wav",
                },
                "nod": {
                    "request_id": "request-1",
                    "channel_id": "default",
                    "device_id": "device-1",
                }
            })
        );
    }

    #[tokio::test]
    async fn a_new_number_alone_shows_and_plays_nothing() {
        let (provider, received) = apple().await;
        provider.push_badge(&device(), 0).await.unwrap();
        let (headers, body) = received.lock().unwrap().pop().unwrap();
        assert_eq!(headers["apns-push-type"], "alert");
        assert_eq!(headers["apns-collapse-id"], "badge");
        assert_eq!(body, json!({ "aps": { "badge": 0 } }));
    }

    #[test]
    fn hidden_and_redacted_previews_never_reach_apple() {
        let fallback = json!({ "title": "Nod", "body": "Open Nod to review this request." });
        let mut redacted = request();
        redacted.notification.redact = true;
        assert_eq!(payload(&device(), &redacted, 1)["aps"]["alert"], fallback);
        redacted.notification.title = Some("Work".to_string());
        redacted.notification.body = Some("Something is waiting".to_string());
        assert_eq!(
            payload(&device(), &redacted, 1)["aps"]["alert"],
            json!({ "title": "Work", "body": "Something is waiting" })
        );

        // The device's own setting wins over the sender's preview text.
        let mut private = device();
        private.notification_preferences.hide_content = true;
        assert_eq!(payload(&private, &redacted, 1)["aps"]["alert"], fallback);
    }

    #[test]
    fn a_title_only_card_still_has_a_body() {
        let mut bare = request();
        bare.summary.clear();
        bare.body_markdown.clear();
        assert_eq!(
            payload(&device(), &bare, 1)["aps"]["alert"]["body"],
            "Open Nod to review this request."
        );
    }

    #[test]
    fn silent_drops_the_sound_and_blank_uses_the_default() {
        let mut device = device();
        for (setting, expected) in [
            ("silent", None),
            ("none", None),
            (" ", Some("default")),
            ("chime.wav", Some("chime.wav")),
        ] {
            device.notification_sound = setting.to_string();
            let sent = payload(&device, &request(), 1);
            assert_eq!(sent["aps"].get("sound").and_then(Value::as_str), expected);
        }
    }

    #[tokio::test]
    async fn rejections_say_whether_to_retry_and_whether_the_token_is_dead() {
        let (provider, _) = apple().await;
        let mut device = device();
        for (token, retryable, invalid_token) in [
            ("expired", false, true),
            ("invalid", false, true),
            ("credentials", false, false),
            ("throttle", true, false),
            ("huge", true, false),
        ] {
            device.push_token = Some(token.to_string());
            let error = provider
                .push_request(&device, &request(), 1)
                .await
                .unwrap_err();
            let failure = error.downcast_ref::<DeliveryFailure>().unwrap();
            assert_eq!(
                (failure.retryable, failure.invalid_token),
                (retryable, invalid_token)
            );
            assert!(failure.message.len() < 240);
        }
    }

    #[tokio::test]
    async fn the_provider_token_is_reused_until_it_ages_out() {
        let (provider, _) = apple().await;
        // ES256 signatures differ every time, so equal tokens mean a reused one.
        let first = provider.provider_token().unwrap();
        assert_eq!(provider.provider_token().unwrap(), first);
        provider.token.lock().unwrap().as_mut().unwrap().issued_at -= TOKEN_REFRESH_AFTER_SECS + 1;
        assert_ne!(provider.provider_token().unwrap(), first);
    }

    #[test]
    fn push_reaches_only_a_registered_device_of_the_configured_app() {
        let dir = tempfile::tempdir().unwrap();
        let mut notifications = NotificationsConfig::default();
        let off = Push::from_config(&notifications).unwrap();
        assert_eq!(off.mode(), NotificationDeliveryMode::Websocket);
        assert!(!off.reaches(&device()));

        notifications.apns_direct = config(&dir);
        let push = Push::from_config(&notifications).unwrap();
        assert_eq!(push.mode(), NotificationDeliveryMode::Push);
        assert!(push.reaches(&device()));
        let changes: [fn(&mut Device); 5] = [
            |device| device.native_app_id = Some("com.example.Other".to_string()),
            |device| device.native_app_id = None,
            |device| device.push_provider = None,
            |device| device.push_token = Some(" ".to_string()),
            |device| device.platform = DevicePlatform::Macos,
        ];
        for change in changes {
            let mut device = device();
            change(&mut device);
            assert!(!push.reaches(&device));
        }
    }

    #[test]
    fn a_bad_key_or_environment_stops_startup() {
        let dir = tempfile::tempdir().unwrap();
        let mut bad = config(&dir);
        bad.environment = Some("staging".to_string());
        assert!(ApplePush::new(&bad).is_err());
        bad.environment = Some(" sandbox ".to_string());
        assert!(ApplePush::new(&bad).is_ok());
        bad.private_key_path = Some(dir.path().join("missing.p8"));
        let error = ApplePush::new(&bad).err().unwrap().to_string();
        assert!(error.contains("missing.p8"), "{error}");
    }
}
