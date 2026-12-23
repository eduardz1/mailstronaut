//! Synthetic MIME behavior; no account, keyring or network activity.

use mailstronaut_mail::compose::{Content, Error, Frozen};

fn draft() -> Content {
    Content {
        from: "Expéditeur <sender@example.test>".into(),
        to: "\"Recipient, Synthetic\" <to@example.test>".into(),
        cc: "copy@example.test".into(),
        bcc: "blind@example.test".into(),
        subject: "Café — 日本語".into(),
        body: "Plain body.\nCafé — 日本語\n.line starting with a dot\n".into(),
        styles: mailstronaut_mail::rich::Styles::default(),
        quote: String::new(),
        in_reply_to: Some("parent@example.test".into()),
        references: vec!["ancestor@example.test".into(), "parent@example.test".into()],
        answer: None,
    }
}

#[test]
fn the_earlier_message_is_sent_below_what_was_written() {
    let mut content = draft();
    content.quote = "> earlier".into();
    content.body = "Mine.\n\n".into();
    assert_eq!(content.text(), "Mine.\n\n> earlier");
    content.body = "\n".into();
    assert_eq!(content.text(), "> earlier");
    let frozen = content.freeze().expect("message");
    assert!(String::from_utf8_lossy(frozen.original()).contains("> earlier"));
}

#[test]
fn formatting_is_sent_beside_the_same_words_in_plain_text() {
    let mut content = draft();
    content.body = "Bring:\n• the good lamp".into();
    content.quote = "On Monday, A wrote:\n> What <now>?".into();
    let good = content.body.find("good").expect("word");
    content
        .styles
        .mark(&(good..good + 4), mailstronaut_mail::rich::Mark::Bold, true);
    for files in [
        vec![],
        vec![mailstronaut_mail::compose::AttachmentData {
            name: "a.txt".into(),
            bytes: b"file".to_vec(),
        }],
    ] {
        let frozen = content.freeze_with_attachments(&files).expect("message");
        let read = mailstronaut_core::mime::project(frozen.original()).expect("decoder");
        assert_eq!(read.attachments.len(), files.len());
        assert_eq!(
            read.text.expect("text").replace("\r\n", "\n").trim_end(),
            "Bring:\n- the good lamp\n\nOn Monday, A wrote:\n> What <now>?"
        );
        let page = read.html.expect("page");
        assert!(page.contains("<ul><li>the <b>good</b> lamp</li></ul>"));
        assert!(page.contains("class=\"gmail_quote\"") && page.contains("What &lt;now&gt;?"));
    }
}

#[test]
fn mime_round_trip_preserves_unicode_ancestry_and_hides_bcc() {
    let content = draft();
    let frozen = content.freeze().expect("valid MIME");
    let projection =
        mailstronaut_core::mime::project(frozen.original()).expect("independent MIME decoder");
    assert_eq!(
        projection.headers.subject.as_deref(),
        Some(content.subject.as_str())
    );
    assert_eq!(
        projection.headers.from[0].name.as_deref(),
        Some("Expéditeur")
    );
    assert_eq!(
        projection.headers.to[0].name.as_deref(),
        Some("Recipient, Synthetic")
    );
    assert_eq!(
        projection.headers.message_id.as_deref(),
        Some(frozen.message_id())
    );
    assert_eq!(projection.headers.in_reply_to, ["parent@example.test"]);
    assert_eq!(
        projection.headers.references,
        ["ancestor@example.test", "parent@example.test"]
    );
    assert!(
        projection
            .text
            .as_deref()
            .is_some_and(|body| body.contains("Café — 日本語"))
    );
    assert_eq!(projection.headers.bcc, []);
    assert!(!String::from_utf8_lossy(frozen.original()).contains("blind@example.test"));
    assert_eq!(frozen.envelope().to().len(), 3);
    assert!(
        frozen
            .envelope()
            .to()
            .iter()
            .any(|address| address.to_string() == "blind@example.test")
    );
    let restored = Frozen::restore(
        frozen.message_id().into(),
        frozen.envelope().from().expect("sender").as_ref(),
        frozen
            .envelope()
            .to()
            .iter()
            .map(ToString::to_string)
            .collect(),
        frozen.original().to_vec(),
    )
    .expect("restore frozen outbox record");
    assert_eq!(restored.original(), frozen.original());
    assert_eq!(restored.message_id(), frozen.message_id());
    assert!(!format!("{frozen:?} {content:?}").contains("Plain body"));
}

#[test]
fn malformed_and_injected_headers_are_rejected_and_bcc_only_is_valid() {
    for field in ["sender", "to", "cc", "bcc", "subject"] {
        let mut content = draft();
        let value = "injected\r\nBcc: injected@example.test".into();
        match field {
            "sender" => content.from = value,
            "to" => content.to = value,
            "cc" => content.cc = value,
            "bcc" => content.bcc = value,
            _ => content.subject = value,
        }
        assert!(matches!(content.freeze(), Err(Error::Invalid)));
    }
    let mut content = draft();
    content.references.push("parent\r\nInjected: true".into());
    assert!(matches!(content.freeze(), Err(Error::Invalid)));
    let mut content = draft();
    content.to.clear();
    content.cc.clear();
    let frozen = content.freeze().expect("blind recipients only");
    assert_eq!(frozen.envelope().to().len(), 1);
    content.bcc.clear();
    assert!(matches!(content.freeze(), Err(Error::Invalid)));
}

#[test]
fn typed_multipart_rejects_unsafe_names_and_bounds_encoded_size() {
    use mailstronaut_mail::compose::{AttachmentData, MAX_ATTACHMENT_BYTES, MAX_MESSAGE_BYTES};
    for name in [
        "",
        ".",
        "..",
        "../x",
        "x/y",
        "x\\y",
        "x\r\nInjected: yes",
        "x\0",
    ] {
        assert!(
            draft()
                .freeze_with_attachments(&[AttachmentData {
                    name: name.into(),
                    bytes: vec![0]
                }])
                .is_err()
        );
    }
    let frozen = draft()
        .freeze_with_attachments(&[AttachmentData {
            name: "max.bin".into(),
            bytes: vec![255; MAX_ATTACHMENT_BYTES],
        }])
        .expect("bounded MIME");
    assert!(frozen.original().len() <= MAX_MESSAGE_BYTES);
    assert!(
        !format!(
            "{:?}",
            AttachmentData {
                name: "private filename".into(),
                bytes: vec![0]
            }
        )
        .contains("private filename")
    );
}

#[test]
fn attachments_carry_their_real_type_and_exact_bytes() {
    use mailstronaut_mail::compose::AttachmentData;
    let sent = [
        ("report.PDF", b"%PDF-1.7\n".as_slice(), "application/pdf"),
        ("photo.jpg", &[0xff, 0xd8, 0], "image/jpeg"),
        // Unix line endings must survive: this is a file, not text to be reflowed.
        ("notes.txt", "caf\u{e9}\nnext\n".as_bytes(), "text/plain"),
        ("script", b"#!/bin/sh\n", "application/octet-stream"),
        (
            "inner.eml",
            b"Subject: x\r\n\r\ny",
            "application/octet-stream",
        ),
    ];
    let files: Vec<_> = sent
        .iter()
        .map(|(name, bytes, _)| AttachmentData {
            name: (*name).into(),
            bytes: bytes.to_vec(),
        })
        .collect();
    let frozen = draft().freeze_with_attachments(&files).expect("MIME");
    assert!(
        !frozen
            .original()
            .windows(2)
            .any(|pair| pair[1] == b'\n' && pair[0] != b'\r'),
        "a bare line feed is refused by some servers"
    );
    let parsed = mailstronaut_core::mime::project(frozen.original()).expect("MIME decoder");
    assert_eq!(parsed.attachments.len(), sent.len());
    for (index, (name, bytes, kind)) in sent.into_iter().enumerate() {
        let part = &parsed.attachments[index];
        assert_eq!(part.name.as_deref(), Some(name));
        assert_eq!(part.media_type.as_deref(), Some(kind));
        assert_eq!(
            parsed.attachment_bytes(index).expect("decoded"),
            bytes,
            "{name}"
        );
    }
    assert!(String::from_utf8_lossy(frozen.original()).contains("text/plain; charset=utf-8"));
}

#[test]
fn a_long_address_is_not_lost_among_others() {
    // Before the @, more than the 64 characters of the standard, as replies to GitHub have.
    let long = format!("reply+{}@reply.example.test", "A1B2C3D4".repeat(10));
    let content = Content {
        from: "Robin <robin@example.test>".into(),
        to: format!("Ada <ada@example.test>, {long}, eve@example.test"),
        bcc: format!("hidden-{long}"),
        subject: "Long".into(),
        body: "Hello".into(),
        ..Content::default()
    };
    let sent = content.freeze().expect("mail");
    let recipients: Vec<_> = sent
        .envelope()
        .to()
        .iter()
        .map(ToString::to_string)
        .collect();
    let hidden = format!("hidden-{long}");
    assert_eq!(
        recipients,
        ["ada@example.test", &long, "eve@example.test", &hidden]
    );
    let raw = String::from_utf8(sent.original().to_vec()).expect("text");
    let raw = raw.replace("\r\n ", " ");
    assert!(
        raw.contains(&format!(
            "To: Ada <ada@example.test>, {long}, eve@example.test"
        )),
        "{raw}"
    );
    assert!(!raw.contains("hidden-") && !raw.contains("Bcc"));
    let again = Frozen::restore(
        sent.message_id().into(),
        "robin@example.test",
        recipients,
        sent.original().to_vec(),
    )
    .expect("the stored mail");
    assert_eq!(again.envelope(), sent.envelope());
}
