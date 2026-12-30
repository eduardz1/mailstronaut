use super::{
    FETCH_BYTES, FETCH_MESSAGES, Metadata,
    folders::{archive_name, folder_roles, kept},
    groups, imap,
};
use crate::store::folders::FolderRole;
use core::num::NonZeroU32;
use mailstronaut_config::Folders;

fn folder(name: &str, attributes: &[&str]) -> imap::Folder {
    imap::Folder {
        wire_name: name.into(),
        selectable: true,
        delimiter: Some("/".into()),
        attributes: attributes.iter().map(|value| (*value).into()).collect(),
    }
}

#[test]
fn downloads_are_bounded_groups_and_a_suspect_travels_alone() {
    let message = |uid, size| Metadata {
        uid: NonZeroU32::new(uid).expect("UID"),
        size,
        received_at: 0,
        seen: false,
        starred: false,
        gmail_id: None,
    };
    let sizes = |suspect, wanted| -> Vec<Vec<u32>> {
        groups(wanted, NonZeroU32::new(suspect))
            .iter()
            .map(|group| group.iter().map(|entry| entry.uid.get()).collect())
            .collect()
    };
    let small = || (1..=5).rev().map(|uid| message(uid, 100)).collect();
    assert_eq!(sizes(0, small()), [[5, 4, 3, 2, 1]]);
    assert_eq!(sizes(3, small()), [vec![5, 4], vec![3], vec![2, 1]]);
    // A large message neither waits for others nor makes them wait.
    let large = vec![message(3, 100), message(2, FETCH_BYTES), message(1, 100)];
    assert_eq!(sizes(0, large), [[3], [2], [1]]);
    let many = (1..=30).map(|uid| message(uid, 1)).collect();
    assert_eq!(sizes(0, many)[0].len(), FETCH_MESSAGES);
}

#[test]
fn special_use_beats_conventional_names_and_an_override_beats_both() {
    let folders = [
        folder("INBOX", &[]),
        folder("Sent", &[]),
        folder("[Gmail]/Sent Mail", &["\\Sent"]),
        folder("Custom outgoing", &[]),
    ];
    assert_eq!(
        folder_roles(&folders, &Folders::default()),
        [("[Gmail]/Sent Mail".to_owned(), FolderRole::Sent)]
    );
    let declared: Folders =
        serde_json::from_str(r#"{"sent":"Custom outgoing"}"#).expect("declared folders");
    assert_eq!(
        folder_roles(&folders, &declared),
        [("Custom outgoing".to_owned(), FolderRole::Sent)]
    );
}

#[test]
fn archiving_uses_all_mail_only_where_there_is_no_archive() {
    let mut folders = vec![folder("INBOX", &[]), folder("[Gmail]/All Mail", &["\\All"])];
    let archive = |folders: &[_]| folder_roles(folders, &Folders::default());
    assert_eq!(
        archive(&folders),
        [("[Gmail]/All Mail".to_owned(), FolderRole::Archive)]
    );
    folders.push(folder("Archive", &[]));
    assert_eq!(
        archive(&folders),
        [("Archive".to_owned(), FolderRole::Archive)]
    );
}

#[test]
fn a_new_archive_sits_beside_the_other_folders_unless_it_is_configured() {
    let none = mailstronaut_config::Folders::default();
    let name = |folders: &[imap::Folder], overrides: &mailstronaut_config::Folders| {
        archive_name(folders, &folder_roles(folders, overrides), overrides)
    };
    let dotted = |name: &str, attributes: &[&str]| imap::Folder {
        delimiter: Some(".".into()),
        ..folder(name, attributes)
    };
    let top = [folder("INBOX", &[]), folder("Sent", &["\\Sent"])];
    assert_eq!(name(&top, &none), "Archive");
    let inside = [dotted("INBOX", &[]), dotted("INBOX.Sent", &["\\Sent"])];
    assert_eq!(name(&inside, &none), "INBOX.Archive");
    assert_eq!(name(&[folder("INBOX", &[])], &none), "Archive");
    let configured = serde_json::from_str(r#"{"archive":"Kept"}"#).expect("folders");
    assert_eq!(name(&inside, &configured), "Kept");
}

#[test]
fn names_are_a_fallback_and_unselectable_or_unknown_folders_gain_no_role() {
    let mut parent = folder("Trash", &["\\Trash"]);
    parent.selectable = false;
    let folders = [
        parent,
        folder("INBOX/Envoyés", &[]),
        folder("Corbeille", &[]),
        folder("Reports", &[]),
    ];
    let declared: Folders =
        serde_json::from_str(r#"{"archive":"Missing"}"#).expect("declared folders");
    assert_eq!(
        folder_roles(&folders, &declared),
        [
            ("INBOX/Envoyés".to_owned(), FolderRole::Sent),
            ("Corbeille".to_owned(), FolderRole::Trash),
        ]
    );
}

#[test]
fn every_folder_is_kept_up_to_date_unless_it_only_repeats_what_others_have() {
    let gmail = [
        folder("INBOX", &[]),
        folder("Lists/Rust", &[]),
        folder("[Gmail]/All Mail", &["\\All"]),
        folder("[Gmail]/Important", &["\\Important"]),
        folder("[Gmail]/Sent Mail", &["\\Sent"]),
        folder("[Gmail]/Spam", &["\\Junk"]),
        folder("[Gmail]/Starred", &["\\Flagged"]),
        folder("[Gmail]/Trash", &["\\Trash"]),
    ];
    let names = |folders: &[imap::Folder], inbox| -> Vec<(String, bool)> {
        let roles = folder_roles(folders, &Folders::default());
        let kept = kept(folders, &roles, inbox);
        kept.into_iter()
            .map(|folder| (folder.name, folder.own))
            .collect()
    };
    let expected = [
        ("[Gmail]/All Mail", false),
        ("[Gmail]/Sent Mail", false),
        ("Lists/Rust", true),
        ("[Gmail]/Spam", true),
    ];
    assert_eq!(
        names(&gmail, "INBOX"),
        expected.map(|(name, own)| (name.to_owned(), own))
    );
    // Somebody may have another inbox, and then this one is a folder like others.
    let two = [folder("Inbox", &[]), folder("Team", &[])];
    assert_eq!(names(&two, "Team"), [("Inbox".to_owned(), true)]);
    assert_eq!(names(&two, "INBOX"), [("Team".to_owned(), true)]);
}
