use super::Store;
use core::time::Duration;
use rusqlite::params;
use std::fs;

#[test]
fn ingestion_reopens_and_shares_blobs_without_collapsing_messages() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    store.ensure_account("a").unwrap();
    store.ensure_account("b").unwrap();
    let first = store.ingest_message("a", b"synthetic mail").unwrap();
    let second = store.ingest_message("a", b"synthetic mail").unwrap();
    let third = store.ingest_message("b", b"synthetic mail").unwrap();
    assert_ne!(first, second);
    assert_ne!(second, third);
    drop(store);
    let mut reopened = Store::open(dir.path()).unwrap();
    let (rows, hashes): (i64, i64) = reopened
        .connection
        .query_row(
            "SELECT count(*), count(DISTINCT blob_hash) FROM messages",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((rows, hashes), (3, 1));
    reopened.collect_orphan_blobs().unwrap();
    assert_eq!(fs::read_dir(&reopened.blobs).unwrap().count(), 1);
}

#[test]
fn writer_lock_prevents_collection_before_reference_commit() {
    let dir = tempfile::tempdir().unwrap();
    let mut writer = Store::open(dir.path()).unwrap();
    writer.ensure_account("a").unwrap();
    let mut collector = Store::open(dir.path()).unwrap();
    collector.connection.busy_timeout(Duration::ZERO).unwrap();
    let tx = writer
        .connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let hash = super::write_blob(&writer.blobs, b"in flight").unwrap();
    collector.collect_orphan_blobs().unwrap_err();
    assert!(writer.blobs.join(&hash).exists());
    tx.execute(
        "INSERT INTO messages (account_id, blob_hash) VALUES ('a', ?1)",
        params![hash],
    )
    .unwrap();
    tx.commit().unwrap();
    collector.collect_orphan_blobs().unwrap();
    assert!(writer.blobs.join(&hash).exists());
    let collector_tx = collector
        .connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    writer.connection.busy_timeout(Duration::ZERO).unwrap();
    writer.ingest_message("a", b"blocked").unwrap_err();
    collector_tx.rollback().unwrap();
}

#[test]
fn failed_insert_leaves_collectible_orphan() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    store.ensure_account("a").unwrap();
    store.connection.execute_batch("CREATE TRIGGER fail_insert BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT, 'test'); END;").unwrap();
    store.ingest_message("a", b"orphan").unwrap_err();
    assert_eq!(fs::read_dir(&store.blobs).unwrap().count(), 1);
    let count: i64 = store
        .connection
        .query_row("SELECT count(*) FROM messages", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
    store.collect_orphan_blobs().unwrap();
    assert_eq!(fs::read_dir(&store.blobs).unwrap().count(), 0);
}

#[test]
fn corruption_and_symlinks_are_rejected_and_unknown_files_retained() {
    use sha2::Digest as _;
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path()).unwrap();
    store.ensure_account("a").unwrap();
    let hash = hex::encode(sha2::Sha256::digest(b"synthetic"));
    let path = store.blobs.join(&hash);
    fs::write(&path, b"corrupted").unwrap();
    assert!(matches!(
        store.ingest_message("a", b"synthetic"),
        Err(super::Error::CorruptBlob)
    ));
    fs::remove_file(&path).unwrap();
    let unrelated = store.blobs.join("unrelated");
    fs::write(&unrelated, b"synthetic").unwrap();
    symlink(&unrelated, &path).unwrap();
    assert!(matches!(
        store.ingest_message("a", b"synthetic"),
        Err(super::Error::CorruptBlob)
    ));
    store.collect_orphan_blobs().unwrap();
    assert!(path.is_symlink());
    assert!(unrelated.exists());
}
