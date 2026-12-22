#[path = "api/support.rs"]
// This integration target uses only part of the shared API fixture helpers.
#[allow(dead_code, unused_imports)]
mod support;
use support::*;

const ADMIN: Option<&str> = Some("admin-test-token");

#[tokio::test]
async fn signed_nonce_rolls_back_with_the_answer_and_exact_retry_succeeds() {
    let app = TestApp::new().await;
    let (device, token) = app.enroll_device("Signed", "ios").await;
    let key = nod_proto::generate_signing_key();
    sqlx::query("UPDATE devices SET signing_key_id='key',signing_key_algorithm='p256_mldsa65_v1',signing_public_key=? WHERE id=?")
        .bind(key.public_key.clone()).bind(&device).execute(&app.pool).await.unwrap();
    let created = create(
        &app,
        json!({"title":"signed","options":[{"id":"approve","kind":"approve","label":"Approve"}]}),
    )
    .await;
    let id = created["request_id"].as_str().unwrap();
    let digest = created["request"]["request_digest"].as_str().unwrap();
    let payload = decision_payload(DecisionPayload {
        request_id: id,
        request_digest: digest,
        option_id: "approve",
        option_kind: "approve",
        user_id: "owner",
        device_id: &device,
        key_id: "key",
        nonce: "rollback",
        signed_at: "2026-05-31T12:00:00.000Z",
        text: "ship",
    });
    let body = json!({"text":"ship","signature":{"key_id":"key","algorithm":"p256_mldsa65_v1","nonce":"rollback","signed_at":"2026-05-31T12:00:00.000Z","request_digest":digest,"signature":nod_proto::sign_payload(&key.private_key, payload.as_bytes()).unwrap()}});
    let uri = format!("/api/v1/requests/{id}/options/approve");
    sqlx::raw_sql("CREATE TRIGGER fail_signed BEFORE UPDATE ON requests WHEN NEW.status='resolved' BEGIN SELECT RAISE(ABORT,'injected'); END;").execute(&app.pool).await.unwrap();
    assert_eq!(
        app.request(Method::POST, &uri, Some(&token), Some(body.clone()))
            .await
            .0,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM decision_nonces")
            .fetch_one(&app.pool)
            .await
            .unwrap(),
        0
    );
    sqlx::query("DROP TRIGGER fail_signed")
        .execute(&app.pool)
        .await
        .unwrap();
    assert_eq!(
        app.request(Method::POST, &uri, Some(&token), Some(body.clone()))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        app.request(Method::POST, &uri, Some(&token), Some(body))
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM decision_nonces")
            .fetch_one(&app.pool)
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn shared_answers_and_cancel_race_only_one_terminal_commit() {
    let app = TestApp::new().await;
    let (_, a) = app.enroll_device("A", "ios").await;
    let (_, b) = app.enroll_device("B", "ios").await;
    let created = create(&app, json!({"title":"race answers"})).await;
    let id = created["request_id"].as_str().unwrap();
    let cancel = format!("/api/v1/requests/{id}/cancel");
    let (a, b, c) = tokio::join!(
        app.decide(&a, id, "dismiss", json!({})),
        app.decide(&b, id, "dismiss", json!({})),
        app.request(Method::POST, &cancel, ADMIN, None)
    );
    let statuses = [a.0, b.0, c.0];
    assert_eq!(statuses.iter().filter(|&&s| s == StatusCode::OK).count(), 1);
    assert_eq!(
        statuses
            .iter()
            .filter(|&&s| s == StatusCode::CONFLICT)
            .count(),
        2
    );
}

async fn create(app: &TestApp, value: Value) -> Value {
    let (status, body) = app
        .request(Method::POST, "/api/v1/requests", ADMIN, Some(value))
        .await;
    assert!(status.is_success(), "{status}: {body}");
    body
}
