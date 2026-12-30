//! A server that says no. What it refuses must never look like mail or folders that are gone.

use std::{fmt::Write as _, num::NonZeroU32, path::PathBuf, sync::Arc};

use mailstronaut_config::{Endpoint, Tls};
use mailstronaut_core::{sync, worker::Worker};
use mailstronaut_mail::imap::{Authentication, Connection, Error, FlagChange};
use secrecy::SecretString;
use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
    net::TcpListener,
};
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;

const CONTEXT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn uid(number: u32) -> NonZeroU32 {
    number.try_into().expect("not zero")
}

/// Mail with the numbers 1 to 3, and what the server does with one command.
fn answer(command: &str, refuses: fn(&str) -> bool) -> String {
    if refuses(command) {
        return "NO not now".into();
    }
    let mut lines = String::new();
    let words: Vec<_> = command.split(' ').collect();
    match words[0] {
        "CAPABILITY" => lines.push_str("* CAPABILITY IMAP4rev1 AUTH=PLAIN\r\n"),
        "AUTHENTICATE" => return "OK [CAPABILITY IMAP4rev1] in".into(),
        "LIST" => lines.push_str("* LIST () \"/\" INBOX\r\n"),
        "SELECT" => lines.push_str(
            "* 3 EXISTS\r\n* OK [UIDVALIDITY 7] x\r\n* OK [UIDNEXT 4] x\r\n* OK [PERMANENTFLAGS (\\Seen \\Flagged)] x\r\n",
        ),
        "UID" if words[1] == "SEARCH" => lines.push_str("* SEARCH 1 2 3\r\n"),
        "UID" if words[1] == "FETCH" => {
            for uid in words[2].split(',') {
                let mail = format!("From: Ada <ada@example.test>\r\nMessage-ID: <{uid}@example.test>\r\nSubject: {uid}\r\n\r\nWords.\r\n");
                let body = if command.contains("BODY.PEEK[]") {
                    format!(" BODY[] {{{}}}\r\n{mail}", mail.len())
                } else {
                    String::new()
                };
                _ = write!(lines, "* {uid} FETCH (UID {uid} FLAGS () RFC822.SIZE {} INTERNALDATE \"29-Oct-2026 10:00:00 +0000\"{body})\r\n", mail.len());
            }
        }
        _ => {}
    }
    lines + "OK done"
}

async fn connect(refuses: fn(&str) -> bool) -> Connection {
    let certificates = rustls_pemfile::certs(&mut include_bytes!("certs/localhost.pem").as_slice())
        .collect::<Result<Vec<_>, _>>()
        .expect("certificate");
    let key =
        rustls_pemfile::private_key(&mut include_bytes!("certs/localhost-key.pem").as_slice())
            .expect("key")
            .expect("a key");
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_no_client_auth()
        .with_single_cert(certificates, key)
        .expect("server");
    let listener = TcpListener::bind("localhost:0").await.expect("port");
    let port = listener.local_addr().expect("address").port();
    tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("client");
        let socket = TlsAcceptor::from(Arc::new(config)).accept(socket).await;
        let mut socket = BufReader::new(socket.expect("TLS"));
        socket.write_all(b"* OK hello\r\n").await.expect("greeting");
        let mut line = String::new();
        while socket.read_line(&mut line).await.is_ok_and(|read| read > 0) {
            let (tag, command) = line.trim_end().split_once(' ').expect("a tag");
            if command == "AUTHENTICATE PLAIN" {
                socket.write_all(b"+ \r\n").await.expect("question");
                socket
                    .read_line(&mut String::new())
                    .await
                    .expect("password");
            }
            let answer = answer(command, refuses);
            let (lines, end) = answer.rsplit_once("\r\n").unwrap_or(("", &answer));
            let gap = if lines.is_empty() { "" } else { "\r\n" };
            let end = end.trim_start();
            let whole = format!("{lines}{gap}{tag} {end}\r\n");
            socket.write_all(whole.as_bytes()).await.expect("answer");
            line.clear();
        }
    });
    let endpoint: Endpoint = serde_json::from_value(
        serde_json::json!({"host": "localhost", "port": port, "security": "tls"}),
    )
    .expect("endpoint");
    let ca = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/certs/ca.pem");
    let trust: Tls = serde_json::from_value(serde_json::json!({"caFiles": [ca]})).expect("trust");
    let password = SecretString::from("SYNTHETIC");
    Connection::connect(
        &endpoint,
        &trust,
        "synthetic",
        Authentication::Password(&password),
        &CancellationToken::new(),
    )
    .await
    .expect("signed in")
}

#[tokio::test]
async fn a_refusal_is_no_empty_answer_and_leaves_the_connection_open() {
    let cancel = CancellationToken::new();
    let mut connection =
        connect(|command| command.starts_with("LIST") || command.starts_with("UID FETCH")).await;
    assert_eq!(connection.folders(&cancel).await, Err(Error::Refused));
    connection.select("INBOX", &cancel).await.expect("selected");
    let one = connection.metadata(&[uid(1)], &cancel).await;
    assert_eq!(one, Err(Error::Refused));
    let one = [uid(1)];
    let marked = connection.set_flags(&one, FlagChange::Seen, true, &cancel);
    assert_eq!(marked.await, Err(Error::Refused), "not taken for deleted");
    // This server has no answer to it, which is not the same as an empty folder.
    let glance = connection.glance("Lists", &cancel).await;
    assert_eq!(glance, Err(Error::Refused));
    assert!(connection.is_open());
}

#[tokio::test]
async fn an_odd_message_id_can_be_asked_for_and_never_ends_the_connection() {
    let cancel = CancellationToken::new();
    let mut connection =
        connect(|command| command.contains("HEADER") && !command.ends_with(r#""<a \"b\\c>""#))
            .await;
    connection.select("INBOX", &cancel).await.expect("selected");
    assert_eq!(
        connection.has_message_id(r#"a "b\c"#, &cancel).await,
        Ok(true)
    );
    assert_eq!(connection.has_message_id("é\n", &cancel).await, Ok(false));
}

#[tokio::test]
async fn a_message_whose_description_is_refused_keeps_no_other_from_arriving() {
    let root = tempfile::tempdir().expect("folder");
    let worker = Worker::open(root.path().to_owned()).await.expect("store");
    let store = worker.handle();
    let cancel = CancellationToken::new();
    let mut connection = connect(|command| {
        command.starts_with("UID FETCH")
            && command
                .split(' ')
                .nth(2)
                .is_some_and(|uids| uids.split(',').any(|uid| uid == "2"))
    })
    .await;
    let folders = mailstronaut_config::Folders::default();
    sync::discover(
        &store,
        &mut connection,
        "a",
        CONTEXT,
        "INBOX",
        &folders,
        &cancel,
    )
    .await
    .expect("folders");
    let mut request = sync::Request {
        account: "a",
        context: CONTEXT,
        folder: "INBOX",
        inbox: true,
        before: None,
        earliest: 0,
        max_original: 1024,
        unreadable: Vec::new(),
        suspect: None,
        sorter: std::sync::Arc::default(),
        arrived: &|| {},
    };
    let refused = sync::page(&store, &mut connection, &request, &cancel).await;
    assert_eq!(
        refused.map(|_| ()),
        Err(sync::Error::Message(uid(2), Error::Refused)),
        "the one at fault is named"
    );
    request.unreadable.push(uid(2));
    let page = sync::page(&store, &mut connection, &request, &cancel).await;
    let page = page.expect("the others");
    assert_eq!((page.downloaded, page.skipped), (2, 1));
    worker.shutdown().await.expect("closed");
}
