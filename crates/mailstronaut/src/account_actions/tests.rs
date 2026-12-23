use std::{path::PathBuf, time::Duration};

use mailstronaut_core::worker::Worker;

use super::*;

#[test]
fn only_a_lost_connection_is_repeated_and_cancellation_never_is() {
    let open = CancellationToken::new();
    assert!(dropped(
        sync::Error::Transport(imap::Error::Disconnected),
        &open
    ));
    assert!(dropped(sync::Error::Transport(imap::Error::Network), &open));
    assert!(!dropped(
        sync::Error::Transport(imap::Error::Authentication),
        &open
    ));
    assert!(!dropped(sync::Error::Transport(imap::Error::Tls), &open));
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(!dropped(
        sync::Error::Transport(imap::Error::Disconnected),
        &cancelled
    ));
}

#[tokio::test]
#[ignore = "requires the explicitly isolated credentials.sh bus and XDG profile"]
async fn private_cancellation_and_validation_never_unlock() {
    let root =
        PathBuf::from(std::env::var_os("MAILSTRONAUT_SECRET_TEST_ROOT").expect("private root"));
    assert!(root.is_absolute());
    assert_eq!(
        std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("private bus"),
        format!("unix:path={}/runtime/bus", root.display())
    );
    let config: Config = serde_json::from_value(serde_json::json!({
        "schemaVersion": 1, "accounts": [{
            "id": "cancel-only", "provider": "icloud", "address": "cancel@example.test", "displayName": "Cancellation fixture",
            "userName": "synthetic", "auth": {"kind": "password", "secretRef": "cancel"}
        }]
    }))
    .expect("fixture configuration");
    assert_eq!(config.validate(), []);
    let account = &config.accounts[0];
    let access = Access::default();
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert_eq!(
        access
            .save_password(account, false, "synthetic-not-stored".into(), &cancel)
            .await
            .err()
            .as_deref(),
        Some(CANCELLED)
    );
    let active = CancellationToken::new();
    assert!(
        access
            .save_password(account, false, String::new(), &active)
            .await
            .is_err()
    );
    assert!(access.sign_in(account, false, &active).await.is_err());
    let worker = Worker::open(root.join("cancel-store"))
        .await
        .expect("private store");
    let handle = worker.handle();
    assert!(
        access
            .sync(&handle, &config, account, None, true, &active)
            .await
            .is_err()
    );
    assert_eq!(
        access
            .sync(&handle, &config, account, None, false, &cancel)
            .await
            .err()
            .as_deref(),
        Some(CANCELLED)
    );
    assert!(access.opened.lock().await.is_none());

    // Poll a real blocked operation before cancellation. No keyring is opened
    // while the foreground mutex is held, even if the implementation regresses.
    let guard = access.opened.lock().await;
    let cancel = CancellationToken::new();
    let pending = access.save_password(account, false, "synthetic-not-stored".into(), &cancel);
    tokio::pin!(pending);
    assert!(
        tokio::time::timeout(Duration::from_millis(20), &mut pending)
            .await
            .is_err()
    );
    cancel.cancel();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), pending)
            .await
            .expect("cancelled queue wait")
            .err()
            .as_deref(),
        Some(CANCELLED)
    );
    drop(guard);
    assert!(access.opened.lock().await.is_none());
    println!("Cancelled/invalid account actions left the keyring unopened and mailbox empty.");
}
#[tokio::test]
#[ignore = "requires the isolated real keyring from credentials.sh"]
async fn private_automatic_access_never_unlocks() {
    let root =
        PathBuf::from(std::env::var_os("MAILSTRONAUT_SECRET_TEST_ROOT").expect("private root"));
    assert!(root.is_absolute());
    assert_eq!(
        std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("private bus"),
        format!("unix:path={}/runtime/bus", root.display())
    );
    assert_eq!(
        PathBuf::from(std::env::var_os("XDG_DATA_HOME").expect("private data")),
        root.join("data")
    );
    let config: Config = serde_json::from_value(serde_json::json!({
        "schemaVersion": 1, "accounts": [{
            "id": "quiet-only", "provider": "icloud", "address": "quiet@example.test", "displayName": "Quiet access fixture",
            "userName": "synthetic", "auth": {"kind": "password", "secretRef": "quiet"}
        }]
    })).expect("fixture declaration");
    assert_eq!(config.validate(), []);
    let account = &config.accounts[0];
    let cancel = CancellationToken::new();
    let foreground = Access::default();
    foreground
        .save_password(account, false, "synthetic-quiet-password".into(), &cancel)
        .await
        .expect("explicit foreground save");
    let cached = Access::default();
    let opened = cached
        .background(&cancel)
        .await
        .expect("quiet native initialization");
    opened
        .session
        .resolve(account, false, &cancel)
        .await
        .expect("existing password resolves without network");
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let unopened = Access::default();
    assert_eq!(
        unopened.background(&cancelled).await.err().as_deref(),
        Some(CANCELLED)
    );
    assert!(unopened.opened.lock().await.is_none());

    let connection = zbus::Connection::session().await.expect("private bus");
    let service = zbus::Proxy::new(
        &connection,
        "org.freedesktop.secrets",
        "/org/freedesktop/secrets",
        "org.freedesktop.Secret.Service",
    )
    .await
    .expect("private service");
    let collection: zbus::OwnedObjectPath = service
        .call("ReadAlias", &("default",))
        .await
        .expect("existing collection");
    let (_, prompt): (Vec<zbus::OwnedObjectPath>, zbus::OwnedObjectPath) = service
        .call("Lock", &(vec![collection],))
        .await
        .expect("lock private keyring");
    assert_eq!(prompt.as_str(), "/");
    let store = Worker::open(root.join("quiet-store"))
        .await
        .expect("private worker");
    let handle = store.handle();
    let outcome = tokio::time::timeout(
        Duration::from_secs(3),
        cached.sync_account(&handle, &config, account, &[], &|_| {}, &cancel),
    )
    .await
    .expect("cached automatic access must not prompt");
    assert!(matches!(outcome, Err(SyncFailure::Stop(message)) if message.contains("locked")));
    let fresh = Access::default();
    let outcome = tokio::time::timeout(
        Duration::from_secs(3),
        fresh.connect_watcher(account, &cancel),
    )
    .await
    .expect("fresh watcher must not prompt");
    assert!(matches!(outcome, Err(SyncFailure::Stop(message)) if message.contains("locked")));
    assert!(fresh.opened.lock().await.is_none());
    store.shutdown().await.expect("stop private worker");
    println!(
        "Automatic credentials: quiet native initialization, cancellation, cached-sync and fresh-IDLE locked denial passed without network or unlock."
    );
}
