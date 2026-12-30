use super::*;
use crate::store::Store;

const DATABASE: &str = "mail.sqlite3";

/// A profile as version 18 left it, with one of everything that only exists here.
fn version_18() -> (tempfile::TempDir, Connection) {
    let root = tempfile::tempdir().expect("profile");
    drop(Store::open(root.path()).expect("current database"));
    let database = Connection::open(root.path().join(DATABASE)).expect("database");
    database
        .execute_batch(
            "PRAGMA wal_autocheckpoint=0; PRAGMA foreign_keys=OFF;
             DROP TABLE rules_used; DROP TABLE older_wanted; DROP INDEX unsorted_mail; DROP INDEX mail_of_sender; DROP INDEX message_answers;
             ALTER TABLE messages DROP COLUMN unsorted; ALTER TABLE messages DROP COLUMN attention;
             ALTER TABLE folders DROP COLUMN sorted_from;
             DROP INDEX flags_to_send;
             CREATE UNIQUE INDEX one_flag_attempt ON pending_operations(account_id) WHERE kind IS NOT NULL AND state='submitted';
             DROP TABLE image_sources;
             DROP TABLE events;
             DROP INDEX answered_events; ALTER TABLE drafts DROP COLUMN event;
             ALTER TABLE backfill DROP COLUMN covered; ALTER TABLE backfill DROP COLUMN fetched;
             DROP INDEX files_unknown; ALTER TABLE messages DROP COLUMN files;
             PRAGMA user_version=18;
             INSERT INTO accounts(id) VALUES('a');
             INSERT INTO messages(id,account_id,preview,blob_hash)
              VALUES(11,'a','https://example.test/ Hello','x'),(12,'a','','y');
             INSERT INTO message_search(rowid,subject,addresses,body)
              VALUES(11,'','','https://example.test/ Hello Ada'),(12,'','','Encrypted');
             INSERT INTO reminders(id,message_id,due_at,state,account_id)
              VALUES('reminder',11,123,'pending','a');
             INSERT INTO drafts(id,content,account_id) VALUES('draft',x'02','a');
             INSERT INTO outbox(id,content,phase,account_id) VALUES('outbox',x'03','pending','a');",
        )
        .expect("version 18");
    (root, database)
}

fn count(connection: &Connection, table: &str) -> i64 {
    connection
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .expect("count")
}

/// Every table and view with its columns, and every other object by name.
fn layout(connection: &Connection) -> Vec<String> {
    connection
        .prepare(
            "SELECT m.type||' '||m.name||' '||COALESCE((
               SELECT group_concat(format('%s %s %d %s %d',c.name,c.type,c.\"notnull\",c.dflt_value,c.pk))
               FROM pragma_table_xinfo(m.name) c),'')
             FROM sqlite_master m ORDER BY 1",
        )
        .expect("query")
        .query_map([], |row| row.get(0))
        .expect("objects")
        .collect::<Result<_, _>>()
        .expect("layout")
}

#[test]
fn an_older_database_becomes_like_a_new_one_and_keeps_its_data_and_a_private_backup() {
    let (root, old) = version_18();
    let upgraded = Store::open(root.path()).expect("upgrade").connection;
    let new = tempfile::tempdir().expect("profile");
    let new = Store::open(new.path()).expect("new").connection;
    assert_eq!(layout(&upgraded), layout(&new));
    assert_eq!(super::version(&upgraded).expect("version"), VERSION);
    assert_eq!(
        count(&upgraded, "pragma_foreign_keys WHERE foreign_keys=1"),
        1
    );
    for table in ["reminders", "drafts", "outbox"] {
        assert_eq!(count(&upgraded, table), 1, "{table}");
    }
    let previews: Vec<String> = upgraded
        .prepare("SELECT preview FROM messages ORDER BY id")
        .expect("query")
        .query_map([], |row| row.get(0))
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("previews");
    assert_eq!(previews, ["Hello Ada", ""]);

    let backups = root.path().join("backups");
    let files = || fs::read_dir(&backups).expect("backups").count();
    let backup = fs::read_dir(&backups)
        .expect("backups")
        .next()
        .expect("one")
        .expect("entry")
        .path();
    let mode = fs::metadata(&backup).expect("backup").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let backup = Connection::open(backup).expect("backup opens");
    assert_eq!(super::version(&backup).expect("version"), 18);
    assert_eq!(count(&backup, "drafts"), 1, "also what was only in the WAL");
    drop((old, upgraded));
    drop(Store::open(root.path()).expect("open again"));
    assert_eq!(files(), 1, "nothing to back up any more");
}

#[test]
fn a_failed_upgrade_changes_nothing() {
    let (root, old) = version_18();
    old.execute(
        "INSERT INTO memberships(account_id,folder_id,uidvalidity,uid,message_id) VALUES('a',7,42,4,999)",
        [],
    )
    .expect("a message that does not exist");
    let before = layout(&old);
    assert!(matches!(Store::open(root.path()), Err(Error::Migration(_))));
    assert_eq!(super::version(&old).expect("version"), 18);
    assert_eq!(layout(&old), before);
    assert_eq!(count(&old, "drafts"), 1);
}

#[test]
fn a_database_of_an_unknown_version_is_left_alone() {
    let (root, old) = version_18();
    for version in [17, VERSION + 1] {
        old.pragma_update(None, "user_version", version)
            .expect("another version");
        assert!(matches!(
            Store::open(root.path()),
            Err(Error::UnsupportedSchema)
        ));
        assert_eq!(super::version(&old).expect("version"), version);
        assert_eq!(count(&old, "drafts"), 1);
    }
}

#[test]
fn a_reminder_never_gets_to_mean_another_message() {
    let root = tempfile::tempdir().expect("profile");
    let mut store = Store::open(root.path()).expect("open");
    store.ensure_account("a").expect("account");
    let first = store.ingest_message("a", b"first").expect("first");
    store
        .connection
        .execute("DELETE FROM messages WHERE id=?1", params![first])
        .expect("removed");
    drop(store);
    let mut store = Store::open(root.path()).expect("open again");
    assert!(store.ingest_message("a", b"second").expect("second") > first);
}
