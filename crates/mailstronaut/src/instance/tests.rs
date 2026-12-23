//! Runs only on a private session bus.

use super::*;

fn private_bus() {
    let root = std::path::PathBuf::from(
        std::env::var_os("MAILSTRONAUT_INSTANCE_ROOT").expect("private fixture root"),
    );
    assert!(root.is_absolute() && root.join("synthetic-instance").is_file());
    assert_eq!(
        std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("private session bus"),
        format!("unix:path={}/runtime/bus", root.display())
    );
}

async fn activate(
    connection: &Connection,
    data: HashMap<String, OwnedVariant>,
) -> zbus::Result<()> {
    connection
        .call_method(Some(NAME), PATH, Some(INTERFACE), "Activate", &(data,))
        .await?
        .body()
        .deserialize()
}

/// A question reaches the running application, and its refusal comes back as it was put.
async fn questions(primary: &Primary) {
    let search = || super::ask(r#"{"search":{}}"#.into());
    search().await.expect_err("nobody answers yet");
    let runtime = std::sync::Arc::new(tokio::runtime::Runtime::new().expect("runtime"));
    let indexes = crate::indexes::Indexes::new(runtime.clone(), None);
    let (desk, _drafts) = Desk::new(runtime.clone(), indexes);
    primary.serve(desk).await.expect("served");
    let refused = search().await.expect_err("no mail is open");
    assert!(refused.contains("has not opened the mail"), "{refused}");
    // The connection keeps the desk, and a runtime may not end inside another one.
    core::mem::forget(runtime);
}

struct Unresponsive;

#[zbus::interface(name = "org.freedesktop.Application")]
impl Unresponsive {
    async fn activate(&self, platform_data: HashMap<String, OwnedVariant>) {
        drop(platform_data);
        std::future::pending::<()>().await;
    }
}

/// Another application's mail link reaches the running window, and nothing else does.
async fn mail_links(primary: &Primary, client: &Connection) {
    questions(primary).await;
    let (links, events) = (primary.links(), primary.activations());
    let token = OwnedVariant::try_from(Variant::from("synthetic-token")).expect("token");
    let open = async |uri: &str| {
        client
            .call_method(
                Some(NAME),
                PATH,
                Some(INTERFACE),
                "Open",
                &(vec![uri], HashMap::from([(TOKEN_KEY, &token)])),
            )
            .await
    };
    assert!(open("https://example.test/").await.is_err());
    assert!(links.is_empty() && events.is_empty());
    open("mailto:reader@example.test").await.expect("mail link");
    assert_eq!(
        links.recv().await.ok(),
        Mailto::parse("mailto:reader@example.test")
    );
    let token = events.recv().await.expect("the window follows a link");
    assert_eq!(token.as_deref(), Some("synthetic-token"));
    assert!(
        launch_profile_mode(
            b"synthetic-profile".to_vec(),
            Duration::from_secs(2),
            false,
            Some("mailto:second@example.test".into()),
        )
        .await
        .expect("forwarded link")
        .is_none()
    );
    assert!(links.recv().await.is_ok() && events.recv().await.is_ok());
}

#[tokio::test]
#[ignore = "requires checks/private-session.sh"]
async fn private_ownership_activation_conflicts_shutdown_and_timeout() {
    private_bus();
    let primary = launch_profile(b"synthetic-profile".to_vec(), Duration::from_secs(2))
        .await
        .expect("first launch")
        .expect("primary ownership");
    let events = primary.activations();
    let mut launches = Vec::new();
    for _ in 0..8 {
        launches.push(tokio::spawn(launch_profile(
            b"synthetic-profile".to_vec(),
            Duration::from_secs(2),
        )));
    }
    for launch in launches {
        assert!(
            launch
                .await
                .expect("secondary task")
                .expect("activation")
                .is_none()
        );
    }
    assert_eq!(events.len(), 1, "activation bursts coalesce");
    events.recv().await.expect("one passive activation");
    assert!(events.is_empty());

    assert!(
        launch_profile_mode(
            b"synthetic-profile".to_vec(),
            Duration::from_secs(2),
            true,
            None
        )
        .await
        .expect("background launch")
        .is_none()
    );
    assert!(
        events.is_empty(),
        "a background relaunch must not open a window"
    );
    assert!(
        launch_profile_mode(
            b"other-profile".to_vec(),
            Duration::from_secs(2),
            true,
            None
        )
        .await
        .is_err(),
        "background relaunch still checks profile identity"
    );

    assert!(
        launch_profile(b"other-profile".to_vec(), Duration::from_secs(2))
            .await
            .is_err()
    );
    assert!(events.is_empty(), "different sources must not activate");
    let client = Connection::session().await.expect("private client");
    activate(&client, HashMap::new())
        .await
        .expect("standard desktop Activate");
    events.recv().await.expect("desktop activation");
    assert!(
        activate(
            &client,
            HashMap::from([(PROFILE_KEY.to_owned(), OwnedVariant::from(false))]),
        )
        .await
        .is_err(),
        "malformed profile data must be refused"
    );
    assert!(events.is_empty());

    mail_links(&primary, &client).await;

    events.close();
    assert!(activate(&client, HashMap::new()).await.is_err());
    primary.close().await.expect("release ownership");
    let next = launch_profile(b"next-profile".to_vec(), Duration::from_secs(2))
        .await
        .expect("restart")
        .expect("new primary after close");
    next.close().await.expect("release next owner");

    let held = zbus::connection::Builder::session()
        .serve_at(PATH, Unresponsive)
        .build()
        .await
        .expect("unresponsive connection");
    held.request_name_with_flags(NAME, fdo::RequestNameFlags::DO_NOT_QUEUE)
        .await
        .expect("held name");
    let started = std::time::Instant::now();
    assert!(
        launch_profile(b"synthetic-profile".to_vec(), Duration::from_millis(150))
            .await
            .is_err()
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    held.close().await.expect("close nonresponsive fixture");
    println!(
        "Single-instance bus: exclusive ownership, concurrent forwarding, coalescing, standard Activate, source conflicts, closed receiver, restart and timeout passed."
    );
}
