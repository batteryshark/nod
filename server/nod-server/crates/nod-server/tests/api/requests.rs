use super::support::*;

#[tokio::test]
async fn user_can_manage_own_registered_devices() {
    let app = TestApp::new().await;
    app.create_user("paul", "Paul").await;
    app.create_user("maya", "Maya").await;
    let (phone_id, phone_token) = app
        .enroll_device_for_user("Paul's Phone", "ios", Some("paul"))
        .await;
    let (mac_id, mac_token) = app
        .enroll_device_for_user("Paul's MacBook", "macos", Some("paul"))
        .await;
    let (maya_id, _maya_token) = app
        .enroll_device_for_user("Maya's Phone", "ios", Some("maya"))
        .await;

    let (status, me) = app
        .request(Method::GET, "/api/v1/users/me", Some(&phone_token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["user"]["id"], "paul");
    assert_eq!(me["current_device"]["id"], phone_id);
    assert_eq!(me["current_device"]["is_current"], true);

    let (status, listed) = app
        .request(
            Method::GET,
            "/api/v1/users/me/devices",
            Some(&phone_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["devices"].as_array().unwrap().len(), 2);
    assert!(listed["devices"]
        .as_array()
        .unwrap()
        .iter()
        .any(|device| device["id"] == mac_id));
    assert!(!listed["devices"]
        .as_array()
        .unwrap()
        .iter()
        .any(|device| device["id"] == maya_id));

    let (status, renamed) = app
        .request(
            Method::PUT,
            &format!("/api/v1/users/me/devices/{mac_id}"),
            Some(&phone_token),
            Some(json!({ "name": "Paul's Mac Studio" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["device"]["name"], "Paul's Mac Studio");
    assert_eq!(renamed["device"]["is_current"], false);

    let (status, forbidden_revoke) = app
        .request(
            Method::DELETE,
            &format!("/api/v1/users/me/devices/{maya_id}"),
            Some(&phone_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{forbidden_revoke}");

    let (status, revoked_sibling) = app
        .request(
            Method::DELETE,
            &format!("/api/v1/users/me/devices/{mac_id}"),
            Some(&phone_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{revoked_sibling}");
    let (status, rejected_sibling) = app
        .request(Method::GET, "/api/v1/channels", Some(&mac_token), None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{rejected_sibling}");

    let (status, revoked_current) = app
        .request(
            Method::DELETE,
            &format!("/api/v1/users/me/devices/{phone_id}"),
            Some(&phone_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{revoked_current}");
    let (status, rejected_current) = app
        .request(Method::GET, "/api/v1/channels", Some(&phone_token), None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{rejected_current}");
}

#[tokio::test]
async fn admin_can_delete_channel_and_related_request_history() {
    let app = TestApp::new().await;
    let (_device_id, device_token) = app.enroll_device("Phone", "ios").await;

    let (status, channel) = app
        .request(
            Method::POST,
            "/api/v1/admin/channels",
            Some("admin-test-token"),
            Some(json!({
                "id": "accidental",
                "name": "Accidental",
                "emoji": "🧯"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{channel}");
    let issuer_token = app.issuer_token_for("accidental").await;

    let (status, created) = app
        .request(
            Method::POST,
            "/api/v1/requests",
            Some(&issuer_token),
            Some(json!({
                "channel_id": "accidental",
                "title": "Delete me",
                "summary": "Temporary",
                "options": [
                    { "id": "approve", "label": "Approve", "kind": "approve" },
                    { "id": "reject", "label": "Reject", "kind": "reject" }
                ]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let request_id = created["request_id"].as_str().unwrap();

    let (status, deleted) = app
        .request(
            Method::DELETE,
            "/api/v1/admin/channels/accidental",
            Some("admin-test-token"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{deleted}");

    let (status, channels) = app
        .request(
            Method::GET,
            "/api/v1/admin/channels",
            Some("admin-test-token"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{channels}");
    assert!(!channels["channels"]
        .as_array()
        .unwrap()
        .iter()
        .any(|channel| channel["id"] == "accidental"));

    let (status, device_channels) = app
        .request(Method::GET, "/api/v1/channels", Some(&device_token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{device_channels}");
    assert!(!device_channels["channels"]
        .as_array()
        .unwrap()
        .iter()
        .any(|channel| channel["id"] == "accidental"));

    let (status, missing_request) = app
        .request(
            Method::GET,
            &format!("/api/v1/requests/{request_id}"),
            Some("admin-test-token"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing_request}");
}

#[tokio::test]
async fn request_rejects_unsafe_urls_and_control_characters() {
    let app = TestApp::new().await;
    let issuer_token = app.issuer_token().await;
    let rejected = [
        json!({ "title": "Bad image", "image_url": "javascript:alert(1)" }),
        json!({ "title": "Relative image", "image_url": "/canary.png" }),
        json!({ "title": "Newline image", "image_url": "https://example.com/a.png\nrequest_id:x" }),
        json!({ "title": "Newline dedupe", "dedupe_key": "deploy\n42" }),
        json!({ "title": "Bad link", "links": [{ "label": "Diff", "url": "file:///etc/passwd" }] }),
        json!({ "title": "Relative link", "links": [{ "label": "Diff", "url": "diff/42" }] }),
        json!({ "title": "Other app", "links": [{ "label": "Call", "url": "tel:5550100" }] }),
        json!({ "title": "Pairing link", "links": [{ "label": "Open the conversation", "url": "openchamber://connect?v=3&i=a&s=b" }] }),
        json!({ "title": "Disguised pairing", "links": [{ "label": "Open the conversation", "url": "openchamber://session@connect/ses_1" }] }),
        json!({ "title": "No conversation", "links": [{ "label": "Open", "url": "openchamber://session/" }] }),
        json!({ "title": "Not a picture", "image_url": "openchamber://session/ses_1" }),
    ];
    for body in rejected {
        let (status, response) = app
            .request(
                Method::POST,
                "/api/v1/requests",
                Some(&issuer_token),
                Some(body.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body} -> {response}");
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM requests")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);

    let (status, created) = app
        .request(
            Method::POST,
            "/api/v1/requests",
            Some(&issuer_token),
            Some(json!({
                "title": "Fine",
                "image_url": "https://example.com/canary.png",
                "dedupe_key": "deploy:42 (canary)",
                "links": [
                    { "label": "Diff", "url": "http://git.internal/diff/42" },
                    { "label": "Open the conversation", "url": "openchamber://session/ses_1" }
                ]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
}

#[tokio::test]
async fn deleting_missing_channel_returns_not_found() {
    let app = TestApp::new().await;

    let (status, response) = app
        .request(
            Method::DELETE,
            "/api/v1/admin/channels/not-here",
            Some("admin-test-token"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{response}");
}

#[tokio::test]
async fn admin_can_create_test_request_without_issuer_token() {
    let app = TestApp::new().await;
    let (_device_id, device_token) = app.enroll_device("Phone", "ios").await;

    let (status, created) = app
        .request(
            Method::POST,
            "/api/v1/admin/test-requests",
            Some("admin-test-token"),
            Some(json!({
                "channel_id": "default",
                "title": "Admin test",
                "summary": "Created from the admin panel",
                "body_markdown": "**Admin** test body",
                "fields": [{ "label": "Environment", "value": "local" }],
                "links": [{ "label": "Runbook", "url": "https://example.com" }],
                "options": [
                    { "id": "approve_notes", "label": "Approve with notes", "kind": "approve_with_text", "text_placeholder": "Notes" },
                    { "id": "reject_reason", "label": "Reject with reason", "kind": "reject_with_text", "text_placeholder": "Reason" }
                ]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["deduped"], false);
    assert_eq!(created["request"]["title"], "Admin test");
    assert_eq!(created["request"]["options"][0]["requires_text"], true);
    assert_eq!(created["request"]["options"][1]["requires_text"], true);

    let (status, listed) = app
        .request(Method::GET, "/api/v1/requests", Some(&device_token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["requests"][0]["id"], created["request_id"]);
}

#[tokio::test]
async fn enrollment_request_option_flow_updates_decision() {
    let app = TestApp::new().await;
    let (device_id, device_token) = app.enroll_device("Phone", "ios").await;
    let issuer_token = app.issuer_token().await;

    let (status, created) = app
        .request(
            Method::POST,
            "/api/v1/requests",
            Some(&issuer_token),
            Some(json!({
                "channel_id": "default",
                "title": "Deploy approval",
                "summary": "Approve production deploy?",
                "body_markdown": "**Production** deploy is waiting.",
                "options": [
                    { "id": "approve", "label": "Approve", "kind": "approve" },
                    {
                        "id": "reject_reason",
                        "label": "Reject with reason",
                        "kind": "reject_with_text",
                        "text_placeholder": "Why?"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let request_id = created["request_id"].as_str().unwrap();

    let (status, listed) = app
        .request(Method::GET, "/api/v1/requests", Some(&device_token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["requests"].as_array().unwrap().len(), 1);

    let (status, resolved) = app
        .decide(&device_token, request_id, "approve", json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["request"]["status"], "resolved");
    assert_eq!(
        resolved["request"]["decision"]["actor_device_id"],
        device_id
    );
    assert_eq!(
        resolved["request"]["decision"]["signature"]["verified"],
        true
    );

    let (status, decision) = app
        .request(
            Method::GET,
            &format!("/api/v1/requests/{request_id}/decision"),
            Some(&issuer_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{decision}");
    assert_eq!(decision["status"], "resolved");
    assert_eq!(decision["decision"]["option_id"], "approve");
}

#[tokio::test]
async fn text_capable_options_accept_empty_text() {
    let app = TestApp::new().await;
    let (_device_id, device_token) = app.enroll_device("Phone", "ios").await;
    let issuer_token = app.issuer_token().await;

    let (status, created) = app
        .request(
            Method::POST,
            "/api/v1/requests",
            Some(&issuer_token),
            Some(json!({
                "channel_id": "default",
                "title": "Review deploy",
                "summary": "Rejecting can include a reason, but does not require one.",
                "options": [
                    {
                        "id": "reject_reason",
                        "label": "Reject with reason",
                        "kind": "reject_with_text",
                        "text_placeholder": "Why?"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["request"]["options"][0]["requires_text"], true);
    let request_id = created["request_id"].as_str().unwrap();

    let (status, resolved) = app
        .decide(
            &device_token,
            request_id,
            "reject_reason",
            json!({ "text": "" }),
        )
        .await;

    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["request"]["status"], "resolved");
    assert_eq!(
        resolved["request"]["decision"]["option_id"],
        "reject_reason"
    );
    assert_eq!(
        resolved["request"]["decision"]["option_kind"],
        "reject_with_text"
    );
    assert!(resolved["request"]["decision"]["text"].is_null());
}

#[tokio::test]
async fn v1_signed_decision_records_verified_signature() {
    let app = TestApp::new().await;
    let key_pair = nod_proto::generate_signing_key();
    let key_id = "test-signing-key";
    let public_key = key_pair.public_key.clone();

    let (status, enrollment) = app
        .request(
            Method::POST,
            "/api/v1/admin/users/owner/enrollment-codes",
            Some("admin-test-token"),
            Some(json!({ "expires_in_seconds": 600 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{enrollment}");
    let code = enrollment["code"].as_str().unwrap();
    let (status, enrolled) = app
        .request(
            Method::POST,
            "/api/v1/enroll",
            None,
            Some(json!({
                "code": code,
                "device_name": "Phone",
                "platform": "ios",
                "signing_key": {
                    "key_id": key_id,
                    "algorithm": "p256_mldsa65_v1",
                    "public_key": public_key
                }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{enrolled}");
    let device_id = enrolled["device_id"].as_str().unwrap();
    let device_token = enrolled["token"].as_str().unwrap();
    let issuer_token = app.issuer_token().await;

    let (status, created) = app
        .request(
            Method::POST,
            "/api/v1/requests",
            Some(&issuer_token),
            Some(json!({
                "channel_id": "default",
                "title": "Approve deploy",
                "summary": "Production deploy is waiting",
                "options": [{ "id": "approve", "label": "Approve", "kind": "approve" }]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let request_id = created["request_id"].as_str().unwrap();
    let request_digest = created["request"]["request_digest"].as_str().unwrap();
    let nonce = "nonce-1";
    let signed_at = "2026-05-31T12:00:00.000Z";
    let text = "ship it";
    let payload = decision_payload(DecisionPayload {
        request_id,
        request_digest,
        option_id: "approve",
        option_kind: "approve",
        user_id: "owner",
        device_id,
        key_id,
        nonce,
        signed_at,
        text,
    });
    let signature = nod_proto::sign_payload(&key_pair.private_key, payload.as_bytes()).unwrap();

    let (status, resolved) = app
        .request(
            Method::POST,
            &format!("/api/v1/requests/{request_id}/options/approve"),
            Some(device_token),
            Some(json!({
                "text": text,
                "signature": {
                    "key_id": key_id,
                    "algorithm": "p256_mldsa65_v1",
                    "nonce": nonce,
                    "signed_at": signed_at,
                    "request_digest": request_digest,
                    "signature": signature
                }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    let decision = &resolved["request"]["decision"];
    assert_eq!(decision["signature"]["verified"], true);
    assert_eq!(decision["signature"]["request_digest"], request_digest);
    assert_eq!(decision["actor_device_id"], device_id);

    // Structured digests issued under the pre-collapse nod-request-v2 tag must
    // still verify for cards already in flight.
    let (status, created) = app
        .request(
            Method::POST,
            "/api/v1/requests",
            Some(&issuer_token),
            Some(json!({
                "channel_id": "default",
                "title": "Approve legacy structured deploy",
                "summary": "Issued under nod-request-v2",
                "options": [{ "id": "approve", "label": "Approve", "kind": "approve" }]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let legacy_request_id = created["request_id"].as_str().unwrap();
    let legacy_wire: nod_proto::Request =
        serde_json::from_value(created["request"].clone()).unwrap();
    let legacy_commitment = legacy_wire
        .signing
        .as_ref()
        .unwrap()
        .recipients_commitment
        .clone();
    let legacy_digest =
        nod_proto::request_digest_legacy_structured_v2(&legacy_wire, &legacy_commitment).unwrap();
    assert_ne!(
        legacy_digest,
        legacy_wire.signing.as_ref().unwrap().request_digest
    );
    let legacy_nonce = "nonce-legacy-structured";
    let legacy_payload = decision_payload(DecisionPayload {
        request_id: legacy_request_id,
        request_digest: &legacy_digest,
        option_id: "approve",
        option_kind: "approve",
        user_id: "owner",
        device_id,
        key_id,
        nonce: legacy_nonce,
        signed_at,
        text,
    });
    let legacy_signature =
        nod_proto::sign_payload(&key_pair.private_key, legacy_payload.as_bytes()).unwrap();
    let (status, legacy_resolved) = app
        .request(
            Method::POST,
            &format!("/api/v1/requests/{legacy_request_id}/options/approve"),
            Some(device_token),
            Some(json!({
                "text": text,
                "signature": {
                    "key_id": key_id,
                    "algorithm": "p256_mldsa65_v1",
                    "nonce": legacy_nonce,
                    "signed_at": signed_at,
                    "request_digest": legacy_digest,
                    "signature": legacy_signature
                }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{legacy_resolved}");
    assert_eq!(
        legacy_resolved["request"]["decision"]["signature"]["verified"],
        true
    );
    assert_eq!(
        legacy_resolved["request"]["decision"]["signature"]["request_digest"],
        json!(legacy_digest)
    );
}

#[tokio::test]
async fn per_user_decision_resolution_tracks_each_user_independently() {
    let app = TestApp::new().await;
    app.create_user("paul", "Paul").await;
    app.create_user("maya", "Maya").await;
    let (_paul_device_id, paul_token) = app
        .enroll_device_for_user("Paul's Phone", "ios", Some("paul"))
        .await;
    let (_maya_device_id, maya_token) = app
        .enroll_device_for_user("Maya's Phone", "ios", Some("maya"))
        .await;
    let issuer_token = app.issuer_token().await;

    let (status, created) = app
        .request(
            Method::POST,
            "/api/v1/requests",
            Some(&issuer_token),
            Some(json!({
                "channel_id": "default",
                "recipients": ["paul", "maya"],
                "decision_resolution": "per_user",
                "title": "Review",
                "summary": "Each user can decide",
                "options": [
                    { "id": "approve", "label": "Approve", "kind": "approve" },
                    { "id": "reject", "label": "Reject", "kind": "reject" }
                ]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let request_id = created["request_id"].as_str().unwrap();

    let (status, paul_resolved) = app
        .decide(&paul_token, request_id, "approve", json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{paul_resolved}");
    assert_eq!(paul_resolved["request"]["status"], "resolved");
    assert_eq!(
        paul_resolved["request"]["decision"]["actor_user_id"],
        "paul"
    );

    let (status, paul_requests) = app
        .request(Method::GET, "/api/v1/requests", Some(&paul_token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{paul_requests}");
    assert_eq!(paul_requests["requests"][0]["status"], "resolved");

    let (status, maya_requests) = app
        .request(Method::GET, "/api/v1/requests", Some(&maya_token), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{maya_requests}");
    assert_eq!(maya_requests["requests"][0]["status"], "pending");

    let (status, aggregate) = app
        .request(
            Method::GET,
            &format!("/api/v1/requests/{request_id}/decision"),
            Some(&issuer_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{aggregate}");
    assert_eq!(aggregate["status"], "pending");
    assert_eq!(aggregate["decisions"].as_array().unwrap().len(), 1);
    assert_eq!(aggregate["pending_recipients"], json!(["maya"]));

    let (status, maya_resolved) = app
        .decide(&maya_token, request_id, "reject", json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{maya_resolved}");
    assert_eq!(
        maya_resolved["request"]["decision"]["actor_user_id"],
        "maya"
    );

    let (status, aggregate) = app
        .request(
            Method::GET,
            &format!("/api/v1/requests/{request_id}/decision"),
            Some(&issuer_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{aggregate}");
    assert_eq!(aggregate["status"], "resolved");
    assert_eq!(aggregate["decisions"].as_array().unwrap().len(), 2);
    assert_eq!(aggregate["pending_recipients"], json!([]));
}

#[tokio::test]
async fn device_can_dismiss_request_without_options() {
    let app = TestApp::new().await;
    let (_device_id, device_token) = app.enroll_device("Phone", "ios").await;
    let issuer_token = app.issuer_token().await;

    let (status, created) = app
        .request(
            Method::POST,
            "/api/v1/requests",
            Some(&issuer_token),
            Some(json!({
                "channel_id": "default",
                "title": "FYI",
                "summary": "No decision needed",
                "body_markdown": "This card should be dismissible."
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["request"]["options"].as_array().unwrap().len(), 0);
    let request_id = created["request_id"].as_str().unwrap();

    let (status, resolved) = app
        .decide(&device_token, request_id, "dismiss", json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["request"]["status"], "resolved");
    assert_eq!(resolved["request"]["decision"]["option_id"], "dismiss");
    assert_eq!(resolved["request"]["decision"]["option_kind"], "dismiss");
    assert_eq!(resolved["request"]["decision"]["option_label"], "Dismiss");
}

#[tokio::test]
async fn device_can_sign_dismiss_for_request_without_options() {
    let app = TestApp::new().await;
    let key_pair = nod_proto::generate_signing_key();
    let key_id = "test-dismiss-signing-key";
    let public_key = key_pair.public_key.clone();

    let (status, enrollment) = app
        .request(
            Method::POST,
            "/api/v1/admin/users/owner/enrollment-codes",
            Some("admin-test-token"),
            Some(json!({ "expires_in_seconds": 600 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{enrollment}");
    let code = enrollment["code"].as_str().unwrap();
    let (status, enrolled) = app
        .request(
            Method::POST,
            "/api/v1/enroll",
            None,
            Some(json!({
                "code": code,
                "device_name": "Phone",
                "platform": "ios",
                "signing_key": {
                    "key_id": key_id,
                    "algorithm": "p256_mldsa65_v1",
                    "public_key": public_key
                }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{enrolled}");
    let device_id = enrolled["device_id"].as_str().unwrap();
    let device_token = enrolled["token"].as_str().unwrap();
    let issuer_token = app.issuer_token().await;

    let (status, created) = app
        .request(
            Method::POST,
            "/api/v1/requests",
            Some(&issuer_token),
            Some(json!({
                "channel_id": "default",
                "title": "FYI",
                "summary": "No decision needed"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let request_id = created["request_id"].as_str().unwrap();
    let request_digest = created["request"]["signing"]["request_digest"]
        .as_str()
        .unwrap();
    let nonce = "dismiss-nonce-1";
    let signed_at = "2026-05-31T12:00:00.000Z";
    let payload = decision_payload(DecisionPayload {
        request_id,
        request_digest,
        option_id: "dismiss",
        option_kind: "dismiss",
        user_id: "owner",
        device_id,
        key_id,
        nonce,
        signed_at,
        text: "",
    });
    let signature = nod_proto::sign_payload(&key_pair.private_key, payload.as_bytes()).unwrap();

    let (status, resolved) = app
        .request(
            Method::POST,
            &format!("/api/v1/requests/{request_id}/options/dismiss"),
            Some(device_token),
            Some(json!({
                "signature": {
                    "key_id": key_id,
                    "algorithm": "p256_mldsa65_v1",
                    "nonce": nonce,
                    "signed_at": signed_at,
                    "request_digest": request_digest,
                    "signature": signature
                }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["request"]["status"], "resolved");
    assert_eq!(resolved["request"]["decision"]["option_id"], "dismiss");
    assert_eq!(
        resolved["request"]["decision"]["signature"]["verified"],
        true
    );
}

#[tokio::test]
async fn enrollment_rejects_retired_p256_public_key_without_consuming_code() {
    let app = TestApp::new().await;
    let key_pair = nod_proto::generate_signing_key();
    let key_id = "test-compact-signing-key";
    // The bare P-256 key that `p256_ecdsa_sha256` devices enrolled with.
    let composite = URL_SAFE_NO_PAD.decode(&key_pair.public_key).unwrap();
    let retired_public_key =
        URL_SAFE_NO_PAD.encode(&composite[1..1 + nod_proto::P256_PUBLIC_KEY_LENGTH]);

    let (status, enrollment) = app
        .request(
            Method::POST,
            "/api/v1/admin/users/owner/enrollment-codes",
            Some("admin-test-token"),
            Some(json!({ "expires_in_seconds": 600 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{enrollment}");
    let code = enrollment["code"].as_str().unwrap();
    let (status, rejected) = app
        .request(
            Method::POST,
            "/api/v1/enroll",
            None,
            Some(json!({
                "code": code,
                "device_name": "Phone",
                "platform": "ios",
                "signing_key": {
                    "key_id": key_id,
                    "algorithm": "p256_mldsa65_v1",
                    "public_key": retired_public_key
                }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{rejected}");

    let public_key = key_pair.public_key.clone();
    let (status, enrolled) = app
        .request(
            Method::POST,
            "/api/v1/enroll",
            None,
            Some(json!({
                "code": code,
                "device_name": "Phone",
                "platform": "ios",
                "signing_key": {
                    "key_id": key_id,
                    "algorithm": "p256_mldsa65_v1",
                    "public_key": public_key
                }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{enrolled}");
}

#[tokio::test]
async fn request_list_limit_caps_handled_but_keeps_all_pending() {
    let app = TestApp::new().await;
    let (_device_id, device_token) = app.enroll_device("Phone", "ios").await;
    let issuer_token = app.issuer_token().await;

    for index in 0..3 {
        let (status, created) = app
            .request(
                Method::POST,
                "/api/v1/requests",
                Some(&issuer_token),
                Some(json!({
                    "channel_id": "default",
                    "title": format!("Handled {index}"),
                    "summary": "Already handled"
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        let request_id = created["request_id"].as_str().unwrap();
        let (status, resolved) = app
            .decide(&device_token, request_id, "dismiss", json!({}))
            .await;
        assert_eq!(status, StatusCode::OK, "{resolved}");
    }

    for index in 0..2 {
        let (status, created) = app
            .request(
                Method::POST,
                "/api/v1/requests",
                Some(&issuer_token),
                Some(json!({
                    "channel_id": "default",
                    "title": format!("Pending {index}"),
                    "summary": "Needs attention"
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{created}");
    }

    let (status, listed) = app
        .request(
            Method::GET,
            "/api/v1/requests?limit=1",
            Some(&device_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let requests = listed["requests"].as_array().unwrap();
    assert_eq!(requests.len(), 3, "{listed}");
    assert_eq!(
        requests
            .iter()
            .filter(|request| request["status"] == "pending")
            .count(),
        2
    );
    assert_eq!(
        requests
            .iter()
            .filter(|request| request["status"] != "pending")
            .count(),
        1
    );
}

/// An answer counts only for the card it was given for, so a sender never gets
/// an older card back in place of a different one that asks for approval.
#[tokio::test]
async fn dedupe_refuses_a_different_card_that_asks_for_approval() {
    let app = TestApp::new().await;
    let token = app.issuer_token().await;
    let send = |body: serde_json::Value| {
        app.request(Method::POST, "/api/v1/requests", Some(&token), Some(body))
    };
    let ask = |version: &str, expires_at: &str| {
        json!({
            "title": format!("Deploy {version}"), "dedupe_key": "deploy", "expires_at": expires_at,
            "options": [{ "id": "approve", "label": "Approve", "kind": "approve" }]
        })
    };
    let (status, first) = send(ask("v42", "2099-01-01T00:00:00Z")).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let (status, other) = send(ask("v43", "2099-01-01T00:00:00Z")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{other}");
    // Asking for nothing doesn't get past it either.
    let (status, alert) = send(json!({ "title": "Deploy v43", "dedupe_key": "deploy" })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{alert}");
    // A retry that only works out its deadline again is still the same card.
    let (status, retry) = send(ask("v42", "2099-01-01T00:00:09Z")).await;
    assert_eq!(status, StatusCode::OK, "{retry}");
    assert_eq!(retry["request_id"], first["request_id"]);

    // An alert that is still there stands for the newer one, as before.
    let note = |title: &str| json!({ "title": title, "dedupe_key": "disk" });
    let (_, first) = send(note("Disk 90% full")).await;
    let (status, second) = send(note("Disk 91% full")).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second["request_id"], first["request_id"]);
}

#[tokio::test]
async fn dedupe_returns_existing_pending_request() {
    let app = TestApp::new().await;
    let issuer_token = app.issuer_token().await;
    let payload = json!({
        "channel_id": "default",
        "title": "Same thing",
        "summary": "Only one card",
        "dedupe_key": "agent:permission:123",
        "options": [{ "id": "approve", "label": "Approve", "kind": "approve" }]
    });

    let (status, first) = app
        .request(
            Method::POST,
            "/api/v1/requests",
            Some(&issuer_token),
            Some(payload.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let (status, second) = app
        .request(
            Method::POST,
            "/api/v1/requests",
            Some(&issuer_token),
            Some(payload),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{second}");

    assert_eq!(first["request_id"], second["request_id"]);
    assert_eq!(second["deduped"], true);
}

#[tokio::test]
async fn private_device_views_omit_v1_digest_while_legacy_receipts_still_verify() {
    let app = TestApp::new().await;
    app.create_user("paul", "Paul").await;
    app.create_user("maya", "Maya").await;

    // Paul's device registers a signing key.
    let key_pair = nod_proto::generate_signing_key();
    let key_id = "paul-signing-key";
    let public_key = key_pair.public_key.clone();
    let (status, enrollment) = app
        .request(
            Method::POST,
            "/api/v1/admin/users/paul/enrollment-codes",
            Some("admin-test-token"),
            Some(json!({ "expires_in_seconds": 600 })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{enrollment}");
    let code = enrollment["code"].as_str().unwrap();
    let (status, enrolled) = app
        .request(
            Method::POST,
            "/api/v1/enroll",
            None,
            Some(json!({
                "code": code,
                "device_name": "Paul's Phone",
                "platform": "ios",
                "signing_key": {
                    "key_id": key_id,
                    "algorithm": "p256_mldsa65_v1",
                    "public_key": public_key
                }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{enrolled}");
    let device_id = enrolled["device_id"].as_str().unwrap();
    let paul_token = enrolled["token"].as_str().unwrap();
    let (_maya_device_id, maya_token) = app
        .enroll_device_for_user("Maya's Phone", "ios", Some("maya"))
        .await;
    let issuer_token = app.issuer_token().await;

    // Shared-resolution request addressed to both recipients.
    let (status, created) = app
        .request(
            Method::POST,
            "/api/v1/requests",
            Some(&issuer_token),
            Some(json!({
                "channel_id": "default",
                "recipients": ["paul", "maya"],
                "title": "Approve together",
                "summary": "Either of you can approve",
                "options": [{ "id": "approve", "label": "Approve", "kind": "approve" }]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let request_id = created["request_id"].as_str().unwrap();
    let canonical_digest = created["request"]["request_digest"].as_str().unwrap();

    // Private projections hide unsalted v1 digests to prevent recipient guessing.
    for token in [paul_token, &maya_token] {
        let (status, listed) = app
            .request(Method::GET, "/api/v1/requests", Some(token), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{listed}");
        assert!(listed["requests"][0]["request_digest"].is_null());
        let (status, single) = app
            .request(
                Method::GET,
                &format!("/api/v1/requests/{request_id}"),
                Some(token),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{single}");
        assert!(single["request"]["request_digest"].is_null());
    }

    // Existing v1 receipts bound to an issuer's full snapshot remain valid.
    let device_view_digest = canonical_digest;
    let nonce = "paul-nonce-1";
    let signed_at = "2026-06-10T12:00:00.000Z";
    let text = "looks good";
    let payload = decision_payload(DecisionPayload {
        request_id,
        request_digest: device_view_digest,
        option_id: "approve",
        option_kind: "approve",
        user_id: "paul",
        device_id,
        key_id,
        nonce,
        signed_at,
        text,
    });
    let signature = nod_proto::sign_payload(&key_pair.private_key, payload.as_bytes()).unwrap();
    let (status, resolved) = app
        .request(
            Method::POST,
            &format!("/api/v1/requests/{request_id}/options/approve"),
            Some(paul_token),
            Some(json!({
                "text": text,
                "signature": {
                    "key_id": key_id,
                    "algorithm": "p256_mldsa65_v1",
                    "nonce": nonce,
                    "signed_at": signed_at,
                    "request_digest": device_view_digest,
                    "signature": signature
                }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(
        resolved["request"]["decision"]["signature"]["verified"],
        true
    );
    // The actor's response is their own projection of the shared resolution.
    assert_eq!(resolved["request"]["recipients"], json!(["paul"]));
    assert!(resolved["request"]["request_digest"].is_null());

    // The other recipient sees the shared resolution without the unsalted digest.
    let (status, maya_view) = app
        .request(
            Method::GET,
            &format!("/api/v1/requests/{request_id}"),
            Some(&maya_token),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{maya_view}");
    assert_eq!(maya_view["request"]["status"], "resolved");
    assert!(maya_view["request"]["request_digest"].is_null());
}
