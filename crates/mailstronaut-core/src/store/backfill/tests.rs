use super::{Coverage, FolderCoverage, Pass, Store};

fn pass(next_before: Option<u32>) -> Pass {
    Pass {
        uid_validity: 42,
        context: [7; 32],
        cap_days: None,
        next_before,
        total: Some(300),
        reviewed: 0,
        finished_at: None,
        covered: 300,
    }
}

#[test]
fn a_pass_survives_reopening_and_each_save_replaces_the_last() {
    let root = tempfile::tempdir().expect("profile");
    let folder = {
        let mut store = Store::open(root.path()).expect("store");
        store.ensure_account("a").expect("account");
        let folder = store.ensure_folder("a", "INBOX", true).expect("inbox").id;
        assert_eq!(store.backfill_pass("a", folder).expect("empty"), None);
        store
            .save_backfill("a", folder, &pass(Some(257)))
            .expect("first save");
        store
            .save_backfill(
                "a",
                folder,
                &Pass {
                    reviewed: 128,
                    ..pass(Some(129))
                },
            )
            .expect("second save");
        folder
    };
    let store = Store::open(root.path()).expect("reopened");
    let stored = store
        .backfill_pass("a", folder)
        .expect("read")
        .expect("saved pass");
    assert_eq!(stored.next_before, Some(129));
    assert_eq!(stored.reviewed, 128);
    assert_eq!(stored.context, [7; 32]);
    assert_eq!(stored.total, Some(300));
}

#[test]
fn coverage_reports_each_folder_of_the_asked_accounts_without_inventing_progress() {
    let root = tempfile::tempdir().expect("profile");
    let mut store = Store::open(root.path()).expect("store");
    store.ensure_account("a").expect("account a");
    store.ensure_account("b").expect("account b");
    let inbox = store.ensure_folder("a", "INBOX", true).expect("inbox").id;
    let archive = store
        .ensure_folder("a", "Archive", false)
        .expect("archive")
        .id;
    let trash = store.ensure_folder("a", "Trash", false).expect("trash").id;
    let other = store.ensure_folder("b", "INBOX", true).expect("other").id;
    store
        .save_backfill(
            "a",
            inbox,
            &Pass {
                reviewed: 128,
                total: Some(300),
                ..pass(Some(173))
            },
        )
        .expect("partial pass");
    store
        .save_backfill(
            "a",
            archive,
            &Pass {
                cap_days: Some(30),
                reviewed: 12,
                total: Some(12),
                finished_at: Some(1_000),
                ..pass(None)
            },
        )
        .expect("finished pass");
    store
        .save_backfill("b", other, &pass(None))
        .expect("another account's pass");
    assert_eq!(
        store.coverage(&["a".into()]).expect("coverage"),
        [
            FolderCoverage {
                id: archive,
                account: "a".into(),
                folder: "Archive".into(),
                inbox: false,
                coverage: Coverage::Complete { cap_days: Some(30) },
            },
            FolderCoverage {
                id: inbox,
                account: "a".into(),
                folder: "INBOX".into(),
                inbox: true,
                coverage: Coverage::Partial {
                    reviewed: 128,
                    total: Some(300),
                },
            },
            FolderCoverage {
                id: trash,
                account: "a".into(),
                folder: "Trash".into(),
                inbox: false,
                coverage: Coverage::NotStarted,
            },
        ]
    );
}

#[test]
fn a_pass_belongs_to_one_account_and_folder_and_needs_a_real_folder() {
    let root = tempfile::tempdir().expect("profile");
    let mut store = Store::open(root.path()).expect("store");
    store.ensure_account("a").expect("account a");
    store.ensure_account("b").expect("account b");
    let folder = store.ensure_folder("a", "INBOX", true).expect("inbox").id;
    store
        .save_backfill("a", folder, &pass(None))
        .expect("saved");
    assert_eq!(
        store.backfill_pass("b", folder).expect("other account"),
        None
    );
    assert!(
        store
            .save_backfill("a", folder + 1000, &pass(None))
            .is_err()
    );
}
