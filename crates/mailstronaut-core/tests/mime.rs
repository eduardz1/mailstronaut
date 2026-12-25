//! Synthetic MIME projection behavior.

#[cfg(test)]
mod tests {
    use core::ops::Range;

    use mailstronaut_core::mime::{self, Error};

    fn inline_message(parts: &str) -> Vec<u8> {
        format!("MIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=x\r\n\r\n--x\r\nContent-Type: text/html\r\n\r\n<p>Safe image</p><img src='cid:local'>\r\n{parts}--x--\r\n").into_bytes()
    }

    #[test]
    fn inline_rasters_use_library_transfer_decoding_and_exact_original_identity() {
        let raw = inline_message(
            "--x\r\nContent-Type: IMAGE/PNG; name=../../untrusted.png\r\nContent-ID: <local>\r\nContent-Transfer-Encoding: base64\r\n\r\nYWJj\r\n--x\r\nContent-Type: image/svg+xml\r\nContent-ID: <active>\r\n\r\n<svg onload='alert(1)'/>\r\n",
        );
        let mut projection = mime::project(&raw).expect("related MIME");
        let images = projection
            .inline_rasters()
            .expect("bounded transfer decode");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].content_id, "local");
        assert_eq!(
            images[0].bytes, b"abc",
            "raster signature remains the renderer's separate check"
        );
        projection.original.push(b'!');
        assert!(matches!(
            projection.inline_rasters(),
            Err(Error::InlineResources)
        ));
    }

    #[test]
    fn an_unusable_inline_image_is_left_out_without_costing_the_others() {
        let good = "--x\r\nContent-Type: image/jpg\r\nContent-ID: <local>\r\nContent-Transfer-Encoding: base64\r\n\r\nYWJj\r\n";
        let huge = format!(
            "--x\r\nContent-Type: image/png\r\nContent-ID: <local>\r\n\r\n{}\r\n",
            "x".repeat(mime::MAX_INLINE_BYTES + 1)
        );
        for bad in [good.replace("YWJj", "%%%"), huge] {
            let raw = inline_message(&format!("{bad}{good}"));
            let Ok(projection) = mime::project(&raw) else {
                assert!(raw.len() > mime::MAX_INPUT_BYTES);
                continue;
            };
            let images = projection.inline_rasters().expect("readable original");
            assert_eq!(images.len(), 1);
            assert_eq!(images[0].bytes, b"abc", "types are only a hint");
        }
        let unreferenced =
            mime::project(&inline_message(&good.replace("<local>", "<other>"))).expect("MIME");
        assert!(unreferenced.inline_rasters().expect("original").is_empty());
        assert_eq!(
            unreferenced.listed_attachments().len(),
            1,
            "an image the body does not show stays available as a file"
        );
    }

    #[test]
    fn alternatives_headers_and_encodings() {
        let raw = b"From: =?UTF-8?Q?Ren=C3=A9?= <rene@example.test>\r\nTo: Team: a@example.test, b@example.test;\r\nSubject: =?UTF-8?Q?Caf=C3=A9?=\r\nMessage-ID: <one@example.test>\r\nReferences: <old@example.test> <older@example.test>\r\nIn-Reply-To: <old@example.test>\r\nDate: Tue, 27 Oct 2026 10:00:00 +0000\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=outer\r\n\r\n--outer\r\nContent-Type: multipart/alternative; boundary=inner\r\n\r\n--inner\r\nContent-Type: text/plain; charset=iso-8859-1\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nCaf=E9  plain\r\n--inner\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\nPGI+SFRNTDwvYj4=\r\n--inner--\r\n--outer--\r\n";
        let result = mime::project(raw).expect("synthetic message");
        assert_eq!(result.text.as_deref(), Some("Caf\u{e9}  plain"));
        assert_eq!(result.html.as_deref(), Some("<b>HTML</b>"));
        assert_eq!(result.preview.as_deref(), Some("Caf\u{e9} plain"));
        assert_eq!(result.headers.from[0].name.as_deref(), Some("Ren\u{e9}"));
        assert_eq!(result.headers.to.len(), 2);
        assert_eq!(result.headers.subject.as_deref(), Some("Caf\u{e9}"));
        assert_eq!(result.headers.references.len(), 2);
        assert!(result.headers.date.is_some());
    }

    #[test]
    fn html_preview_attachments_and_duplicate_cid() {
        let raw = b"MIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=x\r\n\r\n--x\r\nContent-Type: text/html\r\n\r\n<p>Hello <b>world</b></p>\r\n--x\r\nContent-Type: image/png; name=a.png\r\nContent-ID: <same>\r\nContent-Transfer-Encoding: base64\r\n\r\nYWJj\r\n--x\r\nContent-Type: image/png; name=b.png\r\nContent-ID: <same>\r\n\r\nxyz\r\n--x--\r\n";
        let result = mime::project(raw).expect("synthetic message");
        assert_eq!(result.preview.as_deref(), Some("Hello world"));
        assert_eq!(result.attachments.len(), 2);
        assert_eq!(
            &result.original[result.attachments[0].raw_body.clone()],
            b"YWJj"
        );
        assert_eq!(result.attachments[0].decoded_size, 3);
    }

    #[test]
    fn bounds_encryption_and_malformed() {
        assert_eq!(
            mime::project(&vec![b'x'; mime::MAX_INPUT_BYTES + 1]),
            Err(Error::InputTooLarge)
        );
        let encrypted = mime::project(b"Content-Type: multipart/encrypted; boundary=x\r\n\r\n--x\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n--x--\r\n").expect("encrypted message");
        assert!(encrypted.status.encrypted_unsupported);
        assert!(encrypted.preview.is_none());
        let raw = format!(
            "Content-Type: text/plain\r\n\r\n{}",
            "a".repeat(mime::MAX_BODY_BYTES + 1)
        );
        let large = mime::project(raw.as_bytes()).expect("large body");
        assert!(large.status.body_truncated);
        assert_eq!(large.text.expect("beginning").len(), mime::MAX_BODY_BYTES);
        let malformed = mime::project(b"Content-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: text/plain\r\nContent-Transfer-Encoding: base64\r\n\r\n%%%\r\n--x--\r\n").expect("malformed message");
        assert!(malformed.status.degraded);
    }

    #[test]
    fn forwarded_message_is_not_outer_body() {
        let raw = b"Content-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: text/plain\r\n\r\nOuter\r\n--x\r\nContent-Type: message/rfc822\r\nContent-Disposition: attachment\r\n\r\nSubject: forwarded\r\n\r\nInner\r\n--x--\r\n";
        let result = mime::project(raw).expect("forwarded message");
        assert_eq!(result.text.as_deref(), Some("Outer"));
        assert_eq!(result.attachments.len(), 1);
        assert_eq!(
            &result.original[result.attachments[0].raw_body.clone()],
            b"Subject: forwarded\r\n\r\nInner"
        );
    }
    #[test]
    fn part_and_attachment_limits_are_reported() {
        let mut raw = String::from("Content-Type: multipart/mixed; boundary=x\r\n\r\n");
        let parts: Range<usize> = 0..300;
        for _ in parts {
            raw.push_str("--x\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment\r\n\r\na\r\n");
        }
        raw.push_str("--x--\r\n");
        let result = mime::project(raw.as_bytes()).expect("bounded multipart");
        assert!(result.status.parts_truncated);
        assert!(result.status.attachments_truncated);
        assert_eq!(result.attachments.len(), mime::MAX_ATTACHMENTS);
    }

    #[test]
    fn missing_headers_still_produce_a_preview() {
        let result = mime::project(b"\r\nhello\r\nworld").expect("headerless message");
        assert!(result.headers.message_id.is_none());
        assert_eq!(result.headers.from.len(), 0);
        assert_eq!(result.preview.as_deref(), Some("hello world"));
    }
    #[test]
    fn inline_encrypted_text_suppresses_all_alternatives() {
        let raw = b"Content-Type: multipart/alternative; boundary=x\r\n\r\n--x\r\nContent-Type: text/plain\r\nContent-Transfer-Encoding: base64\r\n\r\nLS0tLS1CRUdJTiBQR1AgTUVTU0FHRS0tLS0t\r\n--x\r\nContent-Type: text/html\r\n\r\n<p>ciphertext</p>\r\n--x--\r\n";
        let result = mime::project(raw).expect("inline encrypted message");
        assert!(result.status.encrypted_unsupported);
        assert!(result.text.is_none());
        assert!(result.html.is_none());
        assert!(result.preview.is_none());
    }

    #[test]
    fn inline_encryption_is_detected_without_headers_and_words_about_it_are_shown() {
        let marker = "-----BEGIN PGP MESSAGE-----";
        let encrypted = format!("\r\n\r\n{marker}\r\nsynthetic encrypted payload");
        let result = mime::project(encrypted.as_bytes()).expect("inline encrypted message");
        assert!(result.status.encrypted_unsupported);
        assert!(result.text.is_none() && result.html.is_none() && result.preview.is_none());

        let words = format!("\r\nLook for this line:\r\n{marker}\r\n");
        let forwarded = format!(
            "Content-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: text/plain\r\n\r\nSee below.\r\n--x\r\nContent-Type: message/rfc822\r\n\r\nSubject: secret\r\n\r\n{marker}\r\n--x--\r\n"
        );
        for source in [words, forwarded] {
            let result = mime::project(source.as_bytes()).expect("ordinary message");
            assert!(!result.status.encrypted_unsupported && result.text.is_some());
        }
    }

    #[test]
    fn retained_headers_are_bounded_without_inventing_routing_addresses() {
        let subject = "é".repeat(mime::MAX_HEADER_BYTES);
        let address = format!("{}@example.test", "a".repeat(mime::MAX_HEADER_BYTES + 1));
        let references = (0..mime::MAX_HEADER_VALUES + 10)
            .map(|i| format!("<ref-{i}@example.test>"))
            .collect::<Vec<_>>()
            .join(" ");
        let raw = format!(
            "Subject: {subject}\r\nFrom: Oversized <{address}>\r\nReferences: {references}\r\n\r\nReadable body."
        );
        let result = mime::project(raw.as_bytes()).expect("bounded header projection");
        assert!(result.status.headers_truncated);
        assert!(result.headers.subject.as_ref().expect("subject").len() <= mime::MAX_HEADER_BYTES);
        assert!(
            result
                .headers
                .from
                .iter()
                .all(|mailbox| mailbox.address.is_none())
        );
        assert_eq!(result.headers.references.len(), mime::MAX_HEADER_VALUES);
        assert_eq!(result.original, raw.as_bytes());
        assert_eq!(result.text.as_deref(), Some("Readable body."));
    }

    #[test]
    fn oversized_attachment_fields_leave_payloads_and_other_cids_available() {
        let oversized = "a".repeat(mime::MAX_HEADER_BYTES + 1);
        let parts = format!(
            "--x\r\nContent-Type: application/{oversized}\r\nContent-Disposition: attachment; filename=\"{oversized}\"\r\nContent-ID: <{oversized}>\r\n\r\nfirst\r\n\
             --x\r\nContent-Type: image/png\r\nContent-ID: <{oversized}>\r\n\r\nskip\r\n\
             --x\r\nContent-Type: image/png\r\nContent-ID: <local>\r\n\r\nvalid\r\n"
        );
        let raw = inline_message(&parts);
        let projected = mime::project(&raw).expect("synthetic message");
        assert!(projected.status.attachment_metadata_truncated);
        assert!(!projected.status.headers_truncated);
        let attachment = &projected.attachments[0];
        assert!(attachment.name.is_none() && attachment.media_type.is_none());
        assert!(attachment.content_id.is_none());
        assert_eq!(
            projected.attachment_bytes(0).expect("original payload"),
            b"first"
        );
        let images = projected.inline_rasters().expect("remaining local images");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].bytes, b"valid");
        assert_eq!(projected.original, raw);
    }

    #[test]
    fn changing_only_an_attachment_changes_the_revision() {
        let part = "--x\r\nContent-Type: application/pdf\r\nContent-Disposition: inline; filename=agenda.pdf\r\nContent-ID: <agenda>\r\n\r\nfirst\r\n";
        let first = mime::project(&inline_message(part)).expect("synthetic PDF");
        let second =
            mime::project(&inline_message(&part.replace("first", "later"))).expect("updated PDF");
        assert_ne!(first.revision, second.revision);
        assert_eq!(first.preview, second.preview);
        let listed = second.listed_attachments();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].1.name.as_deref(), Some("agenda.pdf"));
        assert_eq!(
            second.attachment_bytes(listed[0].0).expect("file"),
            b"later"
        );
    }
}

#[test]
fn a_photo_between_paragraphs_is_shown_in_place_and_can_be_saved() {
    let original = concat!(
        "From: phone@example.test\r\nSubject: Photo\r\nMIME-Version: 1.0\r\n",
        "Content-Type: multipart/mixed; boundary=b\r\n\r\n",
        "--b\r\nContent-Type: text/plain\r\n\r\nBefore\r\n",
        "--b\r\nContent-Type: image/jpeg; name=IMG_1.jpeg\r\n",
        "Content-Disposition: inline; filename=IMG_1.jpeg\r\n",
        "Content-Transfer-Encoding: base64\r\n\r\n/9j/\r\n",
        "--b\r\nContent-Type: text/plain\r\n\r\nAfter\r\n--b--\r\n",
    );
    let message = mailstronaut_core::mime::project(original.as_bytes()).expect("projection");
    let images = message.inline_rasters().expect("original");
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].bytes, [0xff, 0xd8, 0xff]);
    let page = message.page().expect("page");
    let at = |needle: &str| {
        page.find(needle)
            .unwrap_or_else(|| panic!("{needle}: {page}"))
    };
    let image = at(&format!("cid:{}", images[0].content_id));
    assert!(at("Before") < image && image < at("After"));
    let listed = message.listed_attachments();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].1.file_name(), "IMG_1.jpeg");
    assert_eq!(
        message.attachment_bytes(listed[0].0).expect("decoded"),
        [0xff, 0xd8, 0xff]
    );
}

#[test]
fn listed_attachments_decode_exactly_and_skip_inline_body_images() {
    let original = concat!(
        "From: a@example.test\r\nTo: b@example.test\r\nSubject: Files\r\n",
        "MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n",
        "--b\r\nContent-Type: text/html\r\n\r\n<img src='cid:logo@example.test'>\r\n",
        "--b\r\nContent-Type: application/pdf; name=\"r\u{e9}sum\u{e9}.pdf\"\r\n",
        "Content-Disposition: attachment; filename=\"report.pdf\"\r\n",
        "Content-Transfer-Encoding: base64\r\n\r\nU3ludGhldGljIGZpbGU=\r\n",
        "--b\r\nContent-Type: image/png\r\nContent-ID: <logo@example.test>\r\n",
        "Content-Disposition: inline\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw==\r\n",
        "--b--\r\n",
    );
    // A picture that no page can show, or that was attached as a file, has to be a file.
    for (inline, file) in [
        ("iVBORw==", "SUkqAA=="),
        (
            "Content-Disposition: inline",
            "Content-Disposition: attachment",
        ),
        ("cid:logo@example.test", "logo@example.test"),
    ] {
        let changed = original.replace(inline, file);
        let message = mailstronaut_core::mime::project(changed.as_bytes()).expect("projection");
        assert_eq!(message.listed_attachments().len(), 2, "{file}");
    }
    let message = mailstronaut_core::mime::project(original.as_bytes()).expect("projection");
    let listed = message.listed_attachments();
    assert_eq!(
        listed.len(),
        1,
        "the inline body image is not a listed file"
    );
    let page = message.page().expect("page");
    assert_eq!(page.matches("<img").count(), 1, "and is shown only once");
    assert_eq!(message.inline_rasters().expect("logo").len(), 1);
    let (index, part) = listed[0];
    assert_eq!(part.name.as_deref(), Some("report.pdf"));
    assert_eq!(
        message.attachment_bytes(index).expect("decoded"),
        b"Synthetic file"
    );
    assert!(message.attachment_bytes(99).is_err());
    let mut changed = message.clone();
    changed.original.push(b' ');
    assert!(changed.attachment_bytes(index).is_err(), "changed original");
}

#[test]
fn names_cannot_pretend_to_be_something_else() {
    let message = |headers: &str| {
        let raw = format!("{headers}\r\nMIME-Version: 1.0\r\n\r\n");
        mailstronaut_core::mime::project(raw.as_bytes()).expect("message")
    };
    let name = "ada@bank.test\u{202e}  \u{200b}(tset.live)";
    let read = message(&format!("From: \"{name}\" <eve@evil.test>"));
    let shown = read.headers.from[0].name.as_deref();
    assert_eq!(shown, Some("ada@bank.test (tset.live)"));
    let file = |name: &str| {
        message(&format!(
            "Content-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"{name}\""
        ))
        .attachments[0]
            .file_name()
    };
    assert_eq!(file("invoice\u{202e}fdp.exe"), "invoicefdp.exe");
    assert_eq!(
        file(&format!("report.pdf{}.exe", " ".repeat(150))),
        "report.pdf .exe"
    );
    assert_eq!(file(".profile"), "_profile");
    let long = file(&format!("{}.pdf", "n".repeat(300)));
    assert!(long.len() <= 255 && long.ends_with("n.pdf"), "{long}");
}

#[test]
fn a_damaged_file_can_be_saved_and_is_known_to_be_damaged() {
    let file = |data: &str| {
        let raw = format!(
            "Content-Type: application/pdf\r\nContent-Disposition: attachment; filename=a.pdf\r\nContent-Transfer-Encoding: base64\r\n\r\n{data}\r\n"
        );
        let message = mailstronaut_core::mime::project(raw.as_bytes()).expect("message");
        message.attachment_file(0).expect("file")
    };
    assert_eq!(file("JVBERi0x"), (b"%PDF-1".to_vec(), true));
    let (bytes, whole) = file("JVBERi0x!!!LjQK");
    assert!(bytes.starts_with(b"%PDF-1") && !whole);
}
