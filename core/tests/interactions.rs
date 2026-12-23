mod common;
use common::*;
use discord_core::interactions::{Dispatcher, Router, RouterOptions};
use discord_core::model::Interaction;
use discord_core::{Ctx, HandlerResult, Message};
use std::time::Duration;

fn interaction(n: u64, command: &str) -> Interaction {
    serde_json::from_value(serde_json::json!({
        "id": n.to_string(), "application_id": "100", "type": 2, "token": format!("tok{n}"),
        "data": {"name": command, "type": 1}, "channel_id": "5"
    }))
    .unwrap()
}

async fn ok(ctx: Ctx) -> HandlerResult {
    ctx.reply(Message::text("понг")).await?;
    Ok(())
}
async fn boom(_ctx: Ctx) -> HandlerResult {
    panic!("специально упал");
}
async fn failing(_ctx: Ctx) -> HandlerResult {
    Err("база недоступна, пароль=секрет".into())
}
async fn slow(ctx: Ctx) -> HandlerResult {
    tokio::time::sleep(Duration::from_millis(400)).await;
    ctx.reply(Message::text("готово")).await?;
    Ok(())
}
async fn hang(_ctx: Ctx) -> HandlerResult {
    tokio::time::sleep(Duration::from_secs(3600)).await;
    Ok(())
}

async fn setup() -> (Dispatcher, MockHttp) {
    let mock = MockHttp::start(vec![], Resp::no_content()).await;
    let router = Router::new().command("ok", ok).command("boom", boom).command("fail", failing).command("slow", slow).command("hang", hang);
    let opts = RouterOptions { auto_defer_after: Duration::from_millis(100), handler_timeout: Duration::from_millis(800), max_in_flight: 4 };
    (Dispatcher::new(router, test_rest(&mock.base), opts), mock)
}

#[tokio::test]
async fn reply_goes_out_as_callback_type_4_without_pings() {
    let (d, mock) = setup().await;
    d.dispatch(interaction(1, "ok")).await.unwrap();
    let log = mock.recorded();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].path, "/interactions/1/tok1/callback");
    assert_eq!(log[0].body["type"], 4);
    assert_eq!(log[0].body["data"]["content"], "понг");
    assert_eq!(log[0].body["data"]["allowed_mentions"]["parse"], serde_json::json!([]));
}

#[tokio::test]
async fn panic_is_contained_user_gets_generic_error_and_next_command_works() {
    let (d, mock) = setup().await;
    d.dispatch(interaction(2, "boom")).await.unwrap(); // JoinHandle диспетчера завершился Ok: паника не вылезла
    d.dispatch(interaction(3, "ok")).await.unwrap();
    let log = mock.recorded();
    assert_eq!(log[0].body["type"], 4);
    let text = log[0].body["data"]["content"].as_str().unwrap();
    assert!(text.contains("Код ошибки"), "{text}");
    assert!(!text.contains("специально"), "детали паники не должны уходить пользователю");
    assert_eq!(log[0].body["data"]["flags"], 64);
    assert_eq!(log[1].body["data"]["content"], "понг");
}

#[tokio::test]
async fn handler_error_hides_details_from_user() {
    let (d, mock) = setup().await;
    d.dispatch(interaction(4, "fail")).await.unwrap();
    let log = mock.recorded();
    let text = log[0].body["data"]["content"].as_str().unwrap();
    assert!(!text.contains("секрет") && !text.contains("пароль"));
}

#[tokio::test]
async fn slow_handler_is_auto_deferred_then_edits_original() {
    let (d, mock) = setup().await;
    d.dispatch(interaction(5, "slow")).await.unwrap();
    let log = mock.recorded();
    assert_eq!(log.len(), 2, "{log:#?}");
    assert_eq!((log[0].method.as_str(), log[0].body["type"].clone()), ("POST", serde_json::json!(5)));
    assert_eq!(log[1].method, "PATCH");
    assert_eq!(log[1].path, "/webhooks/100/tok5/messages/@original");
    assert_eq!(log[1].body["content"], "готово");
    // автоотложка ушла раньше, чем закончился хендлер
    assert!(log[1].at.duration_since(log[0].at) >= Duration::from_millis(200));
}

#[tokio::test]
async fn hanging_handler_is_cancelled_by_timeout() {
    let (d, mock) = setup().await;
    d.dispatch(interaction(6, "hang")).await.unwrap();
    let log = mock.recorded();
    assert_eq!(log[0].body["type"], 5); // автоотложка
    let last = log.last().unwrap();
    assert_eq!(last.method, "PATCH");
    assert!(last.body["content"].as_str().unwrap().contains("Код ошибки"));
}

#[tokio::test]
async fn unknown_command_gets_ephemeral_error_not_silence() {
    let (d, mock) = setup().await;
    d.dispatch(interaction(7, "нет-такой")).await.unwrap();
    let log = mock.recorded();
    assert_eq!(log[0].body["data"]["flags"], 64);
}
