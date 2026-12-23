//! What an assistant gets to see, over a private store with synthetic mail.

use core::num::NonZeroU32;

use mailstronaut_core::{
    store::folders::FolderRole,
    store::mailbox::{Flags, Membership},
    worker::Worker,
};
use serde_json::{Value, json};

use super::*;

const LETTER: &str = "From: \"Service des imp\u{f4}ts\" <impots@example.test>\r\nTo: robin@example.test\r\nSubject: Votre dossier\r\nMessage-ID: <letter@example.test>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nMerci d'envoyer l'attestation avant le 30 janvier.\r\n";

struct Fixture {
    desk: Desk,
    drafts: async_channel::Receiver<Prepared>,
    letter: String,
    owner: Worker,
    config: Value,
    _root: tempfile::TempDir,
}

impl Fixture {
    async fn new(runtime: &Arc<Runtime>) -> Self {
        let root = tempfile::tempdir().expect("private profile");
        let owner = Worker::open(root.path().to_owned()).await.expect("worker");
        let store = owner.handle();
        let space = NonZeroU32::new(42).expect("namespace");
        store.ensure_account("work".into()).await.expect("account");
        let mut kept = Vec::new();
        for (name, inbox) in [("INBOX", true), ("Junk", false)] {
            let folder = store
                .ensure_folder("work".into(), name.into(), inbox)
                .await
                .expect("folder")
                .id;
            store
                .select_folder("work".into(), folder, space)
                .await
                .expect("selected");
            let mail = if inbox {
                LETTER.to_owned()
            } else {
                LETTER
                    .replace("letter@", "spam@")
                    .replace("Votre", "Gagnez")
            };
            let membership = Membership {
                folder,
                uid_validity: space,
                uid: NonZeroU32::MIN,
                flags: Flags::default(),
            };
            let id = store
                .cache_message("work".into(), membership, 1_798_000_000, None, mail.into())
                .await
                .expect("cached");
            kept.push(id);
        }
        store
            .assign_folder_roles("work".into(), vec![("Junk".into(), FolderRole::Junk)])
            .await
            .expect("role");
        let config = json!({
            "schemaVersion": 1, "timeZone": "Europe/Paris", "assistants": {"enabled": true},
            "accounts": [{"id":"work","provider":"icloud","address":"robin@example.test","displayName":"Robin",
                "userName":"robin","signature":"Robin","auth":{"kind":"password","secretRef":"a"}}]
        });
        let indexes = Indexes::new(runtime.clone(), None);
        let (desk, drafts) = Desk::new(runtime.clone(), indexes);
        let fixture = Self {
            desk,
            drafts,
            letter: format!("work/{}", kept[0]),
            owner,
            config,
            _root: root,
        };
        fixture.configure(true);
        fixture
    }

    fn configure(&self, enabled: bool) {
        let mut config = self.config.clone();
        config["assistants"]["enabled"] = enabled.into();
        let config = serde_json::from_value(config).expect("synthetic configuration");
        self.desk
            .configure(&Arc::new(config), Some(self.owner.handle()));
    }

    async fn ask(&self, request: Value) -> Result<Value, String> {
        let answer = self.desk.ask(request.to_string()).await?;
        Ok(serde_json::from_str(&answer).expect("JSON"))
    }
}

fn with(test: impl AsyncFnOnce(Fixture)) {
    let runtime = Arc::new(Runtime::new().expect("runtime"));
    let fixture = runtime.block_on(Fixture::new(&runtime));
    runtime.block_on(test(fixture));
}

#[test]
fn nothing_is_told_unless_the_user_allows_it() {
    with(async |fixture| {
        fixture.configure(false);
        for request in [
            json!({"search": {}}),
            json!("attention"),
            json!({"read": {"message": fixture.letter}}),
            json!({"draft": {"text": "Hello"}}),
        ] {
            let refused = fixture.ask(request).await.expect_err("refused");
            assert!(refused.contains("Settings"), "{refused}");
        }
        assert!(fixture.drafts.is_empty());
    });
}

#[test]
fn mail_is_found_by_words_sender_and_day_and_never_in_junk() {
    with(async |fixture| {
        for (search, expected) in [
            (json!({}), 1),
            (json!({"query": "attestation"}), 1),
            (json!({"query": "nothing"}), 0),
            (json!({"sender": "impots@"}), 1),
            (json!({"sender": "somebody"}), 0),
            // 1 798 000 000 is 23 December 2026, 05:26 in Paris.
            (json!({"since": "2026-12-23", "until": "2026-12-23"}), 1),
            (json!({"until": "2026-12-22"}), 0),
            (json!({"account": "robin@example.test"}), 1),
        ] {
            let found = fixture.ask(json!({"search": search})).await.expect("rows");
            let found = found.as_array().expect("list");
            assert_eq!(found.len(), expected, "{search}");
            for row in found {
                assert_eq!(row["message"], fixture.letter.as_str());
                assert_eq!(row["date"], "2026-12-23 05:26");
            }
        }
        for wrong in [json!({"since": "yesterday"}), json!({"account": "other"})] {
            fixture
                .ask(json!({"search": wrong}))
                .await
                .expect_err("a reason");
        }
    });
}

#[test]
fn reading_a_message_leaves_it_unread() {
    with(async |fixture| {
        let read = json!({"read": {"message": fixture.letter}});
        let messages = fixture.ask(read).await.expect("conversation");
        assert_eq!(
            messages[0]["text"],
            "Merci d'envoyer l'attestation avant le 30 janvier."
        );
        assert_eq!(
            messages[0]["from"],
            "Service des imp\u{f4}ts <impots@example.test>"
        );
        let found = fixture.ask(json!({"search": {}})).await.expect("rows");
        assert_eq!(found[0]["unread"], 1);
        for unknown in ["work/999", "home/1", "1", ""] {
            fixture
                .ask(json!({"read": {"message": unknown}}))
                .await
                .expect_err("unknown message");
        }
    });
}

#[test]
fn an_answer_is_left_as_a_draft_to_the_sender() {
    with(async |fixture| {
        let text = "Bonjour,\r\n\r\n- attestation\n- RIB\u{7}\n";
        let answer = json!({"draft": {"text": text, "reply_to": fixture.letter}});
        let left = fixture.ask(answer).await.expect("draft");
        assert_eq!(left["subject"], "Re: Votre dossier");
        let prepared = fixture.drafts.try_recv().expect("shown to the user");
        let store = fixture.owner.handle();
        let draft = store
            .draft(prepared.account, prepared.id)
            .await
            .expect("saved");
        assert!(draft.content.to.contains("impots@example.test"));
        assert_eq!(
            draft.content.body,
            "Bonjour,\n\n• attestation\n• RIB\n\n-- \nRobin"
        );
        assert!(draft.content.quote.contains("> Merci d'envoyer"));
        assert_eq!(
            draft.content.in_reply_to.as_deref(),
            Some("letter@example.test")
        );
        // A draft is all it is: nothing waits to be sent.
        let outbox = store.outbox(vec!["work".into()]).await.expect("outbox");
        assert!(outbox.is_empty());

        let new = json!({"draft": {"text": "Hi", "to": "ada@example.test\nBcc: x@example.test", "subject": "Tea"}});
        let left = fixture.ask(new).await.expect("draft");
        assert_eq!(left["to"], "ada@example.test Bcc: x@example.test");
        fixture
            .ask(json!({"draft": {"text": " \n"}}))
            .await
            .expect_err("no text");
    });
}

#[test]
fn a_draft_is_changed_by_the_editor_and_not_behind_its_back() {
    with(async |fixture| {
        let answer = json!({"draft": {"text": "One", "reply_to": fixture.letter}});
        let left = fixture.ask(answer).await.expect("draft");
        fixture.drafts.try_recv().expect("shown to the user");
        let drafts = fixture.ask(json!("drafts")).await.expect("drafts");
        assert_eq!(drafts[0]["draft"], left["draft"]);
        assert_eq!(drafts[0]["text"], "One");
        assert!(
            drafts[0]["answers"]
                .as_str()
                .expect("quote")
                .contains("> Merci")
        );

        let change =
            json!({"draft": {"draft": left["draft"], "text": "- two", "subject": "Dossier"}});
        let changed = fixture.ask(change).await.expect("change");
        assert_eq!(changed["subject"], "Dossier");
        assert_eq!(changed["to"], left["to"]);
        let change = fixture
            .drafts
            .try_recv()
            .expect("shown")
            .change
            .expect("change");
        assert_eq!(change.text, "• two");
        assert!(change.to.is_none());
        let drafts = fixture.ask(json!("drafts")).await.expect("drafts");
        assert_eq!(drafts[0]["text"], "One");

        let gone = json!({"draft": {"draft": "work/gone", "text": "Two"}});
        fixture.ask(gone).await.expect_err("no such draft");
    });
}

#[test]
fn a_page_is_read_without_the_gaps_of_its_layout() {
    let mail = mailstronaut_core::mime::project(
        b"Content-Type: text/plain\r\n\r\nOne\r\n \r\n\r\n\r\nTwo  \r\nThree\r\n\r\nOn Monday, A wrote:\r\n> Zero\r\n",
    )
    .expect("message");
    assert_eq!(text(&mail, false), "One\n\nTwo\nThree");
    assert!(text(&mail, true).ends_with("> Zero"));
}
