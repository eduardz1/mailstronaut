use super::service::{MAX_SLEEP, PAUSE, Update, sleep_for};
use std::time::Duration;

#[test]
fn the_loop_wakes_for_the_earliest_reminder_and_never_sleeps_unbounded() {
    assert_eq!(sleep_for(None, 100), MAX_SLEEP);
    assert_eq!(sleep_for(Some(120), 100), Duration::from_secs(20));
    assert_eq!(sleep_for(Some(100 + 86_400), 100), PAUSE);
    // Overdue work retries soon rather than spinning.
    assert_eq!(sleep_for(Some(50), 100), Duration::from_secs(1));
}

#[test]
fn the_scheduler_reports_new_reminders_without_a_window() {
    use mailstronaut_core::{store::Store, worker::Worker};
    use std::sync::Arc;
    use tokio::sync::Notify;
    use tokio_util::sync::CancellationToken;

    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async {
        let root = tempfile::tempdir().expect("private profile");
        let mut store = Store::open(root.path()).expect("store");
        store.ensure_account("a").expect("account");
        let message = store.ingest_message("a", b"Subject: Synthetic\r\n\r\nFixture.").expect("message");
        drop(store);
        let owner = Worker::open(root.path().to_owned()).await.expect("worker");
        let handle = owner.handle();
        let config = serde_json::from_value(serde_json::json!({"schemaVersion":1,"accounts":[{"id":"a","provider":"icloud","address":"a@example.test","displayName":"A","userName":"a","auth":{"kind":"password","secretRef":"a"}}]})).expect("config");
        let wake = Arc::new(Notify::new());
        let (service, mut updates) = super::service::Service::start(runtime.handle(), handle.clone(), Arc::new(config), wake.clone(), super::service::Desktop::default(), &CancellationToken::new());
        let mut has_message = async || match updates.recv().await.expect("service alive") {
            Update::Current(records, _) => records.iter().any(|record| record.message == message),
            _ => false,
        };
        assert!(!has_message().await);
        handle.schedule_reminder(super::Schedule {
            account: "a".into(), message, due_at: super::now() + 3600,
            time_zone: "UTC".into(), now: super::now(), expected: None,
        }).await.expect("schedule");
        wake.notify_one();
        tokio::time::timeout(Duration::from_secs(2), async { while !has_message().await {} })
            .await
            .expect("the new reminder is reported");
        drop(service);
        owner.shutdown().await.expect("shutdown");
    });
}

#[tokio::test]
async fn reminder_engine_stops_when_its_update_consumer_stalls() {
    use mailstronaut_core::worker::Worker;
    use std::sync::Arc;
    use tokio::sync::{Notify, mpsc};
    use tokio_util::sync::CancellationToken;

    let root = tempfile::tempdir().expect("private profile");
    let owner = Worker::open(root.path().to_owned()).await.expect("worker");
    let config = serde_json::from_value(serde_json::json!({
        "schemaVersion": 1, "accounts": []
    }))
    .expect("config");
    let (updates, mut receiver) = mpsc::channel(1);
    updates
        .send(Update::Error("occupied"))
        .await
        .expect("fill channel");
    let cancel = CancellationToken::new();
    let task = tokio::spawn(super::service::engine(
        owner.handle(),
        Arc::new(config),
        Arc::new(Notify::new()),
        super::service::Desktop::default(),
        updates,
        cancel.clone(),
    ));
    // The initial store read completes before the first snapshot can be sent.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!task.is_finished());
    cancel.cancel();
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .expect("engine must stop")
        .expect("task");
    assert!(matches!(receiver.recv().await, Some(Update::Error(_))));
    owner.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn notification_actions_are_fenced_and_do_not_need_a_window() {
    use super::{Schedule, State, desktop, now, service::handle_action};
    use mailstronaut_core::{store::Store, worker::Worker};
    let root = tempfile::tempdir().expect("private profile");
    let mut store = Store::open(root.path()).expect("store");
    store.ensure_account("a").expect("account");
    let message = store
        .ingest_message("a", b"Subject: Synthetic\r\n\r\nFixture.")
        .expect("message");
    drop(store);
    let owner = Worker::open(root.path().to_owned()).await.expect("worker");
    let handle = owner.handle();
    let config: mailstronaut_config::Config = serde_json::from_value(serde_json::json!({"schemaVersion":1,"timeZone":"UTC","accounts":[{"id":"a","provider":"icloud","address":"a@example.test","displayName":"A","userName":"a","auth":{"kind":"password","secretRef":"a"}}]})).expect("config");
    let first = handle
        .schedule_reminder(Schedule {
            account: "a".into(),
            message,
            due_at: now() + 120,
            time_zone: "UTC".into(),
            now: now(),
            expected: None,
        })
        .await
        .expect("schedule");
    let action = |generation, kind| desktop::Action {
        notification: first.notification.clone(),
        generation,
        kind,
    };
    assert!(
        handle_action(
            &handle,
            &config,
            action(first.generation, desktop::Kind::Open)
        )
        .await
        .expect("open")
        .is_some()
    );
    assert!(
        handle_action(
            &handle,
            &config,
            action(first.generation, desktop::Kind::Again)
        )
        .await
        .expect("reschedule")
        .is_none()
    );
    let next = handle
        .reminder_for("a".into(), message)
        .await
        .expect("read")
        .expect("reminder");
    assert_eq!(next.generation, first.generation + 1);
    assert!((3500..=3600).contains(&(next.due_at - now())));
    assert!(
        handle_action(
            &handle,
            &config,
            action(first.generation, desktop::Kind::Dismiss)
        )
        .await
        .expect("stale ignored")
        .is_none()
    );
    assert_eq!(
        handle
            .reminder_for("a".into(), message)
            .await
            .expect("read")
            .expect("reminder")
            .state,
        State::Pending
    );
    handle_action(
        &handle,
        &config,
        action(next.generation, desktop::Kind::Dismiss),
    )
    .await
    .expect("dismiss");
    assert_eq!(
        handle
            .reminder_for("a".into(), message)
            .await
            .expect("read")
            .expect("reminder")
            .state,
        State::Cancelled
    );
    owner.shutdown().await.expect("shutdown");
}
