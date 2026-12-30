use super::{Pass, Store};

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
fn a_folder_is_unfetched_until_a_pass_reached_its_beginning_once() {
    let root = tempfile::tempdir().expect("profile");
    let mut store = Store::open(root.path()).expect("store");
    store.ensure_account("a").expect("account a");
    store.ensure_account("b").expect("account b");
    let inbox = store.ensure_folder("a", "INBOX", true).expect("inbox").id;
    let empty = store.ensure_folder("a", "Empty", false).expect("empty").id;
    store.ensure_folder("b", "INBOX", true).expect("other");
    let unfetched = |store: &Store| store.unfetched(&["a".into()]).expect("folders");
    assert_eq!(unfetched(&store), [inbox, empty]);

    let nothing = Pass {
        total: Some(0),
        ..pass(Some(1))
    };
    store.save_backfill("a", empty, &nothing).expect("empty");
    let save = |pass| store.save_backfill("a", inbox, &pass).expect("saved");
    save(pass(Some(129)));
    assert_eq!(unfetched(&store), [inbox]);
    save(Pass {
        finished_at: Some(1_000),
        ..pass(None)
    });
    assert_eq!(unfetched(&store), [0; 0]);
    // It is walked again after a while.
    save(pass(Some(301)));
    assert_eq!(unfetched(&store), [0; 0]);
    // The server numbered its mail anew, so none of it is known.
    save(Pass {
        uid_validity: 43,
        ..pass(Some(301))
    });
    assert_eq!(unfetched(&store), [inbox]);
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
