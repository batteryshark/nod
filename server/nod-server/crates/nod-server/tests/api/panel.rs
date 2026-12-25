//! What the admin page relies on: one token per channel, refused cards that
//! leave a trace, delivery failures that say why, and Touch ID.

use super::support::*;
use p256::{
    ecdsa::{signature::Signer, Signature, SigningKey},
    pkcs8::EncodePublicKey,
};

const ORIGIN: &str = "https://nod.example:8444";

async fn send(app: &TestApp, token: &str, card: Value) -> (StatusCode, Value) {
    app.request(Method::POST, "/api/v1/requests", Some(token), Some(card))
        .await
}

async fn new_channel(app: &TestApp, id: &str) {
    app.admin(Method::POST, "/channels", Some(json!({"id":id,"name":id})))
        .await;
}

fn sender<'a>(overview: &'a Value, name: &str) -> &'a Value {
    overview["senders"]
        .as_array()
        .unwrap()
        .iter()
        .find(|sender| sender["name"] == name)
        .unwrap()
}

#[tokio::test]
async fn the_token_decides_the_channel_and_moving_a_sender_needs_no_script_change() {
    let app = TestApp::new().await;
    let (_, phone) = app.enroll_device("Phone", "ios").await;
    new_channel(&app, "vault").await;
    let token = app.issuer_token_for("vault").await;
    // The script names a channel that never existed.
    let card = json!({"title":"One","channel_id":"no-such-channel"});
    let (status, created) = send(&app, &token, card.clone()).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["request"]["channel_id"], "vault");
    // The new channel already has its owner in it, so the card reaches someone.
    assert_eq!(created["request"]["recipients"], json!(["owner"]));

    let overview = app.admin(Method::GET, "/overview", None).await;
    let id = sender(&overview, "tests")["id"].as_str().unwrap();
    app.admin(
        Method::PUT,
        &format!("/issuer-tokens/{id}"),
        Some(json!({"channel_id":"default"})),
    )
    .await;
    let (_, moved) = send(&app, &token, card).await;
    assert_eq!(moved["request"]["channel_id"], "default");

    // A card that was waiting when its sender moved can still be read and
    // withdrawn by that sender, and by no other.
    let first = created["request_id"].as_str().unwrap();
    let read = format!("/api/v1/requests/{first}/decision");
    let cancel = format!("/api/v1/requests/{first}/cancel");
    let stranger = app.issuer_token().await;
    for (method, uri) in [(Method::GET, &read), (Method::POST, &cancel)] {
        let (status, _) = app
            .request(method.clone(), uri, Some(&stranger), None)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, body) = app.request(method, uri, Some(&token), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, _) = app
        .request(Method::GET, "/api/v1/admin/overview", Some(&phone), None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn deleting_a_channel_moves_or_removes_its_senders() {
    let app = TestApp::new().await;
    new_channel(&app, "one").await;
    let token = app.issuer_token_for("one").await;
    app.admin(
        Method::DELETE,
        "/channels/one?move_senders_to=default",
        None,
    )
    .await;
    let (status, body) = send(&app, &token, json!({"title":"Still works"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    new_channel(&app, "two").await;
    let token = app.issuer_token_for("two").await;
    app.admin(Method::DELETE, "/channels/two", None).await;
    let (status, _) = send(&app, &token, json!({"title":"Removed"})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn removing_a_sender_can_be_undone_and_replacing_its_token_cannot() {
    let app = TestApp::new().await;
    let token = app.issuer_token().await;
    let overview = app.admin(Method::GET, "/overview", None).await;
    let path = format!(
        "/issuer-tokens/{}",
        sender(&overview, "tests")["id"].as_str().unwrap()
    );
    app.admin(Method::DELETE, &path, None).await;
    let (status, _) = send(&app, &token, json!({"title":"Gone"})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let overview = app.admin(Method::GET, "/overview", None).await;
    assert!(overview["removed"][0]["tried_at"].is_string(), "{overview}");

    app.admin(Method::POST, &format!("{path}/restore"), None)
        .await;
    let (status, _) = send(&app, &token, json!({"title":"Back"})).await;
    assert_eq!(status, StatusCode::OK);

    let replaced = app
        .admin(Method::POST, &format!("{path}/replace"), None)
        .await;
    let (status, _) = send(&app, &token, json!({"title":"Old"})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let new = replaced["token"].as_str().unwrap();
    let (status, _) = send(&app, new, json!({"title":"New"})).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn refused_cards_are_listed_with_a_reason_and_never_reach_a_device() {
    let app = TestApp::new().await;
    let (_, phone) = app.enroll_device("Phone", "ios").await;
    let token = app.issuer_token().await;
    let old = app.old_token_with_scopes(["requests:write:other"]).await;
    let any = app.old_token_with_scopes(["requests:write"]).await;
    send(&app, &any, json!({"title":"Lost","channel_id":"pruned"})).await;
    send(&app, &any, json!({"title":"Nobody","recipients":["ghost"]})).await;
    let late = json!({"title":"Late","expires_at":"2020-01-01T00:00:00Z"});
    for _ in 0..3 {
        let (status, _) = send(&app, &token, late.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let (status, _) = send(&app, &token, json!({"title":"Typo","chanel_id":"x"})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = send(&app, &old, json!({"title":"Wrong channel"})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for secret in ["stranger-1", "stranger-2"] {
        let (status, _) = send(&app, secret, json!({"title":"Injected title"})).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    let page = app.admin(Method::GET, "/cards?show=missed", None).await;
    let cards = page["cards"].as_array().unwrap();
    let find = |title: &str| {
        cards
            .iter()
            .find(|card| card["title"] == title)
            .unwrap_or_else(|| panic!("{title} missing: {page}"))
    };
    assert_eq!(cards.len(), 6, "{page}");
    assert_eq!(find("Lost")["reason"], "There is no channel pruned.");
    assert_eq!(
        find("Nobody")["reason"],
        "It was addressed to someone Nod doesn't know."
    );
    assert_eq!(find("Late")["times"], 3);
    assert_eq!(find("Late")["reason"], "Its deadline had already passed.");
    assert_eq!(find("Late")["sender"], "tests");
    assert!(find("Typo")["error"]
        .as_str()
        .unwrap()
        .contains("chanel_id"));
    assert_eq!(
        find("Wrong channel")["reason"],
        "Its token can't send to default."
    );
    // Strangers share one row and get none of their own text onto the page.
    assert_eq!(find("Untitled card")["sender"], "Unknown sender");
    assert_eq!(find("Untitled card")["times"], 2);

    let overview = app.admin(Method::GET, "/overview", None).await;
    assert_eq!(overview["refusals"].as_array().unwrap().len(), 4);
    // A card that gets through ends the complaint about that sender.
    let (status, _) = send(&app, &token, json!({"title":"Fine","recipients":["owner"]})).await;
    assert_eq!(status, StatusCode::OK);
    let overview = app.admin(Method::GET, "/overview", None).await;
    assert_eq!(overview["refusals"].as_array().unwrap().len(), 3);

    let (_, inbox) = app
        .request(Method::GET, "/api/v1/requests", Some(&phone), None)
        .await;
    assert_eq!(inbox["requests"].as_array().unwrap().len(), 1);
    assert_eq!(inbox["requests"][0]["title"], "Fine");
}

#[tokio::test]
async fn cards_show_titles_answers_and_delivery_but_never_the_body() {
    let app = TestApp::new_with_config(|config| {
        config.notifications.apns_direct = super::admin::apns_config();
    })
    .await;
    let (phone_id, phone) = app.enroll_device("Phone", "ios").await;
    let token = app.issuer_token().await;
    let mut ids = Vec::new();
    for index in 0..62 {
        let card = json!({
            "title": format!("Card {index}"),
            "body_markdown": "private body",
            "options": [{"id":"approve","label":"Approve now","kind":"approve"}],
        });
        let (_, created) = send(&app, &token, card).await;
        ids.push(created["request_id"].as_str().unwrap().to_string());
    }
    let (status, _) = app.decide(&phone, &ids[61], "approve", json!({})).await;
    assert_eq!(status, StatusCode::OK);

    let first = app.admin(Method::GET, "/cards", None).await;
    assert_eq!(first["cards"].as_array().unwrap().len(), 60);
    assert_eq!(first["waiting"], 61);
    assert!(!first.to_string().contains("private body"));
    let answered = &first["cards"][0];
    assert_eq!(
        answered["answer"],
        json!({"kind":"approve","label":"Approve now","user_id":"owner","device":"Phone","signed":true})
    );
    // This phone never registered for alerts, and the card says so.
    assert_eq!(answered["alerts"][0]["missed"], true);
    let next = first["next"].as_str().unwrap();
    let rest = app
        .admin(Method::GET, &format!("/cards?before={next}"), None)
        .await;
    assert_eq!(rest["cards"].as_array().unwrap().len(), 2);
    assert!(rest["next"].is_null());

    let found = app
        .admin(Method::GET, "/cards?q=TESTS%20card%2017", None)
        .await;
    assert_eq!(found["cards"].as_array().unwrap().len(), 1, "{found}");
    let waiting = app
        .admin(
            Method::GET,
            &format!("/cards?show=waiting&device={phone_id}&q=61"),
            None,
        )
        .await;
    assert_eq!(waiting["cards"], json!([]));

    let overview = app.admin(Method::GET, "/overview", None).await;
    let device = &overview["devices"][0];
    assert_eq!(device["no_alerts"]["missed"], 62, "{device}");
    assert_eq!(device["key_fingerprint"].as_str().unwrap().len(), 16);
    // Registering, as opening the app does, clears it.
    app.request(
        Method::PUT,
        "/api/v1/devices/me/push-token",
        Some(&phone),
        Some(json!({"provider":"apple_apns","token":"t","native_app_id":"com.example.NodTests"})),
    )
    .await;
    let overview = app.admin(Method::GET, "/overview", None).await;
    assert!(overview["devices"][0]["no_alerts"].is_null(), "{overview}");
}

#[tokio::test]
async fn an_alert_still_being_tried_counts_as_missed_until_it_arrives() {
    let app = TestApp::new_with_config(|config| {
        config.notifications.apns_direct = super::admin::apns_config();
    })
    .await;
    let (_, phone) = app.enroll_device("Phone", "ios").await;
    app.request(
        Method::PUT,
        "/api/v1/devices/me/push-token",
        Some(&phone),
        Some(json!({"provider":"apple_apns","token":"t","native_app_id":"com.example.NodTests"})),
    )
    .await;
    send(&app, &app.issuer_token().await, json!({"title":"Waiting"})).await;
    for (status, attempts, missed) in [
        ("queued", 2, false),
        ("queued", 3, true),
        ("sending", 9, true),
        ("accepted", 10, false),
    ] {
        sqlx::query("UPDATE push_deliveries SET status=?,attempts=?,error='no route'")
            .bind(status)
            .bind(attempts)
            .execute(&app.pool)
            .await
            .unwrap();
        let page = app.admin(Method::GET, "/cards?show=missed", None).await;
        assert_eq!(page["cards"].as_array().unwrap().len(), missed as usize);
        let overview = app.admin(Method::GET, "/overview", None).await;
        let warned = !overview["devices"][0]["no_alerts"].is_null();
        assert_eq!(warned, missed, "{status} {attempts}: {overview}");
    }
}

/// A passkey as the Mac's Secure Enclave would hold it, for tests.
struct Touch {
    id: String,
    key: SigningKey,
}

impl Touch {
    fn new() -> Self {
        Self {
            id: b64(b"credential-1"),
            key: SigningKey::random(&mut p256::elliptic_curve::rand_core::OsRng),
        }
    }

    fn client_data(kind: &str, challenge: &str, origin: &str) -> Vec<u8> {
        json!({"type":kind,"challenge":challenge,"origin":origin,"crossOrigin":false})
            .to_string()
            .into_bytes()
    }

    fn authenticator_data(host: &str, flags: u8) -> Vec<u8> {
        use sha2::{Digest, Sha256};
        let mut data = Sha256::digest(host.as_bytes()).to_vec();
        data.extend([flags, 0, 0, 0, 0]);
        data
    }

    fn registration(&self, challenge: &str) -> Value {
        let key = self.key.verifying_key().to_public_key_der().unwrap();
        json!({
            "id": self.id,
            "name": "Studio Mac",
            "public_key": b64(key.as_bytes()),
            "client_data": b64(&Self::client_data("webauthn.create", challenge, ORIGIN)),
            "authenticator_data": b64(&Self::authenticator_data("nod.example", 0x45)),
        })
    }

    fn assertion(&self, challenge: &str, origin: &str, flags: u8) -> Value {
        use sha2::{Digest, Sha256};
        let client_data = Self::client_data("webauthn.get", challenge, origin);
        let data = Self::authenticator_data("nod.example", flags);
        let signed = [data.as_slice(), &Sha256::digest(&client_data)].concat();
        let signature: Signature = self.key.sign(&signed);
        json!({
            "id": self.id,
            "client_data": b64(&client_data),
            "authenticator_data": b64(&data),
            "signature": b64(signature.to_der().as_bytes()),
        })
    }
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

async fn challenge(app: &TestApp, purpose: &str) -> String {
    let (status, value) = app
        .request(
            Method::POST,
            "/admin/challenge",
            None,
            Some(json!({"purpose":purpose})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    value["challenge"].as_str().unwrap().to_string()
}

async fn session(app: &TestApp, uri: &str, body: Value) -> (StatusCode, String) {
    let (status, headers, _) = app
        .request_raw(Method::POST, uri, None, None, Some(body))
        .await;
    let cookie = headers
        .get(header::SET_COOKIE)
        .and_then(|value| value.to_str().ok()?.split(';').next())
        .unwrap_or_default()
        .to_string();
    (status, cookie)
}

#[tokio::test]
async fn touch_id_signs_in_and_guards_adding_a_device() {
    let app = TestApp::new().await;
    let touch = Touch::new();
    let token_login = json!({"token":"admin-test-token"});
    let (_, cookie) = session(&app, "/admin/session", token_login).await;
    let passkeys = "/api/v1/admin/passkeys";
    let codes = "/api/v1/admin/users/owner/enrollment-codes";
    let post = async |uri: &str, body: Value| {
        let (status, _, value) = app
            .request_with_cookie(Method::POST, uri, &cookie, Some(body))
            .await;
        (status, value)
    };
    // Before a passkey exists, a session may add a device, as it always could.
    let (status, code) = post(codes, json!({"server_url":"https://nod.example/"})).await;
    assert_eq!(status, StatusCode::OK, "{code}");
    let link = format!(
        "nod://enroll?server=https%3A%2F%2Fnod.example&code={}",
        code["code"].as_str().unwrap()
    );
    assert_eq!(code["link"], link);
    assert!(code["qr"]["size"].as_u64().unwrap() >= 21);

    // A session alone cannot register one: software in the browser could too.
    let registration = touch.registration(&challenge(&app, "register").await);
    let (status, refused) = post(passkeys, json!({"passkey":registration})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(refused["error"], "confirmation_required");
    let registration = touch.registration(&challenge(&app, "register").await);
    let with_token = json!({"passkey":registration,"confirm":{"token":"admin-test-token"}});
    let (status, body) = post(passkeys, with_token).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Sign in with a touch.
    let sign_in = "/admin/session/passkey";
    let good = touch.assertion(&challenge(&app, "sign_in").await, ORIGIN, 0x05);
    let (status, touched) = session(&app, sign_in, good.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = app
        .request_with_cookie(Method::GET, "/api/v1/admin/overview", &touched, None)
        .await;
    assert_eq!(status, StatusCode::OK);

    // A replay, a touch meant for something else, another site, a tap without
    // Touch ID or the password, and another key are all refused.
    let other_purpose = challenge(&app, "add_device").await;
    let mut other_key = Touch::new();
    other_key.id = touch.id.clone();
    for bad in [
        good,
        touch.assertion(&other_purpose, ORIGIN, 0x05),
        touch.assertion(
            &challenge(&app, "sign_in").await,
            "https://nod.example:9999",
            0x05,
        ),
        touch.assertion(&challenge(&app, "sign_in").await, ORIGIN, 0x01),
        other_key.assertion(&challenge(&app, "sign_in").await, ORIGIN, 0x05),
    ] {
        let (status, cookie) = session(&app, sign_in, bad).await;
        assert_eq!((status, cookie.as_str()), (StatusCode::FORBIDDEN, ""));
    }

    // Now the session is no longer enough to add a device or drop the passkey.
    let (status, refused) = post(codes, json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(refused["error"], "confirmation_required");
    let uri = format!("{passkeys}/{}", touch.id);
    let (status, _, _) = app
        .request_with_cookie(Method::DELETE, &uri, &cookie, Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let fresh = touch.assertion(&challenge(&app, "add_device").await, ORIGIN, 0x05);
    let (status, body) = post(codes, json!({"confirm":{"passkey":fresh}})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = post(codes, json!({"confirm":{"token":"admin-test-token"}})).await;
    assert_eq!(status, StatusCode::OK);
    // Scripts that hold the admin token are unaffected.
    app.admin(
        Method::POST,
        "/users/owner/enrollment-codes",
        Some(json!({})),
    )
    .await;
}
