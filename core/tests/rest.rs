mod common;
use common::*;
use discord_core::Error;
use reqwest::Method;
use std::time::Duration;

#[tokio::test]
async fn waits_for_bucket_reset_when_remaining_is_zero() {
    let b = |r: Resp| r.header("x-ratelimit-bucket", "abc").header("x-ratelimit-limit", "1").header("x-ratelimit-remaining", "0");
    let mock = MockHttp::start(vec![b(Resp::ok("{}")).header("x-ratelimit-reset-after", "0.4"), b(Resp::ok("{}")).header("x-ratelimit-reset-after", "0.4")], Resp::ok("{}")).await;
    let rest = test_rest(&mock.base);
    rest.request(Method::GET, "/channels/1/messages", None).await.unwrap();
    rest.request(Method::GET, "/channels/1/messages", None).await.unwrap();
    let log = mock.recorded();
    let gap = log[1].at.duration_since(log[0].at);
    assert!(gap >= Duration::from_millis(350), "второй запрос ушёл слишком рано: {gap:?}");
    assert_eq!(log[0].auth.as_deref(), Some("Bot test-token"));
}

#[tokio::test]
async fn different_major_parameter_does_not_wait() {
    let r = || Resp::ok("{}").header("x-ratelimit-bucket", "abc").header("x-ratelimit-remaining", "0").header("x-ratelimit-reset-after", "2");
    let mock = MockHttp::start(vec![r(), r()], Resp::ok("{}")).await;
    let rest = test_rest(&mock.base);
    rest.request(Method::GET, "/channels/1/messages", None).await.unwrap();
    let t = std::time::Instant::now();
    rest.request(Method::GET, "/channels/2/messages", None).await.unwrap();
    assert!(t.elapsed() < Duration::from_millis(500), "другой канал не должен ждать");
}

#[tokio::test]
async fn retries_after_429_and_succeeds() {
    let mock = MockHttp::start(
        vec![Resp::status(429, r#"{"message":"You are being rate limited.","retry_after":0.25,"global":false}"#), Resp::ok(r#"{"id":"1"}"#)],
        Resp::ok("{}"),
    )
    .await;
    let rest = test_rest(&mock.base);
    let t = std::time::Instant::now();
    let v = rest.request(Method::POST, "/channels/5/messages", Some(&serde_json::json!({"content": "x"}))).await.unwrap();
    assert_eq!(v["id"], "1");
    assert!(t.elapsed() >= Duration::from_millis(230));
    assert_eq!(mock.recorded().len(), 2);
}

#[tokio::test]
async fn gives_up_after_max_retries() {
    let r = || Resp::status(429, r#"{"retry_after":0.01,"global":false}"#);
    let mock = MockHttp::start(vec![], r()).await;
    let rest = test_rest(&mock.base);
    let e = rest.request(Method::GET, "/channels/5/messages", None).await.unwrap_err();
    assert!(matches!(e, Error::RateLimited(_)), "{e:?}");
    assert_eq!(mock.recorded().len(), 4); // первая попытка + 3 повтора
}

#[tokio::test]
async fn global_429_blocks_other_routes() {
    let mock = MockHttp::start(vec![Resp::status(429, r#"{"retry_after":0.3,"global":true}"#).header("x-ratelimit-global", "true")], Resp::ok("{}")).await;
    let rest = test_rest(&mock.base);
    let r2 = rest.clone();
    let a = tokio::spawn(async move { r2.request(Method::GET, "/users/@me", None).await });
    tokio::time::sleep(Duration::from_millis(80)).await; // пусть первый получит 429
    let t = std::time::Instant::now();
    rest.request(Method::GET, "/gateway/bot", None).await.unwrap();
    assert!(t.elapsed() >= Duration::from_millis(150), "глобальная пауза не соблюдена: {:?}", t.elapsed());
    a.await.unwrap().unwrap();
}

#[tokio::test]
async fn interaction_callback_has_no_auth_and_api_errors_are_typed() {
    let mock = MockHttp::start(vec![Resp::no_content(), Resp::status(403, r#"{"code":50013,"message":"Missing Permissions"}"#)], Resp::ok("{}")).await;
    let rest = test_rest(&mock.base);
    rest.interaction_callback(discord_core::Id(1), "tok", 4, Some(serde_json::json!({"content": "x"}))).await.unwrap();
    let e = rest.request(Method::DELETE, "/channels/9/messages/8", None).await.unwrap_err();
    assert!(matches!(e, Error::Api { status: 403, code: Some(50013), .. }), "{e:?}");
    let log = mock.recorded();
    assert_eq!(log[0].auth, None);
    assert_eq!(log[0].body["type"], 4);
    assert_eq!(log[1].auth.as_deref(), Some("Bot test-token"));
}

#[tokio::test]
async fn retries_gateway_errors_for_idempotent_requests() {
    let mock = MockHttp::start(vec![Resp::status(502, ""), Resp::ok(r#"{"url":"wss://x","shards":1,"session_start_limit":{"total":1000,"remaining":999,"reset_after":1,"max_concurrency":1}}"#)], Resp::ok("{}")).await;
    let rest = test_rest(&mock.base);
    let g = rest.gateway_bot().await.unwrap();
    assert_eq!(g.session_start_limit.max_concurrency, 1);
    assert_eq!(mock.recorded().len(), 2);
}
