use super::*;

fn vector(axis: usize) -> Vec<f32> {
    let mut vector = vec![0.; DIMENSIONS];
    vector[axis] = 1.;
    vector
}
fn entry(id: i64, axis: usize) -> Embedding {
    Embedding {
        id,
        source: "a".repeat(64),
        vectors: vec![vector(axis)],
        truncated: false,
    }
}
fn allowed(ids: &[i64]) -> BTreeMap<i64, String> {
    ids.iter().map(|id| (*id, "a".repeat(64))).collect()
}
#[test]
fn revisions_and_scope_are_checked_before_the_limit_and_windows_are_deduplicated() {
    let directory = tempfile::tempdir().expect("private cache");
    let mut index = Index::open(directory.path(), "policy-a").expect("index");
    let mut first = entry(1, 0);
    first.vectors.push(vector(1));
    first.truncated = true;
    index.put(first).expect("first");
    index.put(entry(2, 2)).expect("second");
    index.put(entry(3, 0)).expect("foreign");
    assert_eq!(
        index
            .search(&vector(0), &allowed(&[1, 2]), 2)
            .expect("query"),
        [1, 2]
    );
    assert_eq!(
        index
            .search_above(&vector(0), &allowed(&[1, 2]), 2, 0.371)
            .expect("related floor"),
        [1]
    );
    assert_eq!(
        index
            .search_above(&vector(0), &allowed(&[2]), 2, 0.371)
            .expect("unrelated"),
        Vec::<i64>::new()
    );
    assert!(
        index
            .search_above(&vector(0), &allowed(&[1]), 2, f32::NAN)
            .is_err()
    );
    let mut scope = allowed(&[1, 2]);
    scope.insert(1, "b".repeat(64));
    assert_eq!(
        index.search(&vector(0), &scope, 1).expect("revision fence"),
        [2]
    );
    assert_eq!(
        index
            .search(&vector(0), &BTreeMap::new(), 1)
            .expect("empty"),
        Vec::<i64>::new()
    );
    assert_eq!(index.coverage().expect("counts"), (3, 1));
    assert!(index.contains(1, &"a".repeat(64)).expect("replay"));
    assert!(!index.contains(1, &"b".repeat(64)).expect("changed source"));
    assert!(index.search(&[f32::NAN; DIMENSIONS], &scope, 1).is_err());
}
#[test]
fn a_second_writer_is_refused_and_failed_commits_cannot_answer_searches() {
    let directory = tempfile::tempdir().expect("private cache");
    let mut index = Index::open(directory.path(), "policy-a").expect("index");
    assert!(matches!(
        Index::open(directory.path(), "policy-a"),
        Err(Error::Busy)
    ));
    index.put(entry(1, 0)).expect("first");
    let mut replacement = entry(1, 1);
    replacement.source = "b".repeat(64);
    index.put(replacement).expect("replace all old windows");
    assert_eq!(
        index
            .search(&vector(0), &allowed(&[1]), 1)
            .expect("old revision"),
        Vec::<i64>::new()
    );
    let scope = std::iter::once((1, "b".repeat(64))).collect();
    assert_eq!(
        index.search(&vector(1), &scope, 1).expect("new revision"),
        [1]
    );
    index
        .connection
        .execute("DROP TABLE vectors", [])
        .expect("simulate write failure");
    assert!(index.put(entry(2, 0)).is_err());
    assert!(index.search(&vector(1), &scope, 1).is_err());
    assert!(index.checkpoint().is_err());
    assert!(index.put(entry(3, 0)).is_err());
}

#[test]
fn missing_or_damaged_checkpoint_rebuilds_durable_vectors_and_model_changes_invalidate() {
    let directory = tempfile::tempdir().expect("private cache");
    let mut index = Index::open(directory.path(), "policy-a").expect("index");
    index.put(entry(1, 0)).expect("first");
    // No checkpoint: the cache transaction alone preserves the expensive embedding.
    drop(index);
    let mut index = Index::open(directory.path(), "policy-a").expect("rebuild");
    assert_eq!(
        index.search(&vector(0), &allowed(&[1]), 1).expect("query"),
        [1]
    );
    index.checkpoint().expect("checkpoint");
    drop(index);
    let mut index = Index::open(directory.path(), "policy-a").expect("checkpoint reopen");
    assert_eq!(
        index.search(&vector(0), &allowed(&[1]), 1).expect("query"),
        [1]
    );
    index.put(entry(2, 1)).expect("after checkpoint");
    drop(index);
    let mut index = Index::open(directory.path(), "policy-a").expect("stale checkpoint");
    assert_eq!(
        index
            .search(&vector(1), &allowed(&[1, 2]), 1)
            .expect("query"),
        [2]
    );
    index.checkpoint().expect("updated");
    drop(index);
    fs::write(directory.path().join("vectors.usearch"), b"corrupt graph").expect("damage");
    let mut index = Index::open(directory.path(), "policy-a").expect("checksum recovery");
    assert_eq!(
        index
            .search(&vector(0), &allowed(&[1, 2]), 1)
            .expect("query"),
        [1]
    );
    index.remove(1).expect("remove");
    index.checkpoint().expect("removed checkpoint");
    drop(index);
    let index = Index::open(directory.path(), "policy-a").expect("removed reopen");
    assert_eq!(
        index
            .search(&vector(0), &allowed(&[1, 2]), 2)
            .expect("query"),
        [2]
    );
    drop(index);
    let index = Index::open(directory.path(), "policy-b").expect("new policy");
    assert_eq!(index.coverage().expect("counts"), (0, 0));
    assert_eq!(
        index
            .search(&vector(0), &allowed(&[1, 2]), 2)
            .expect("query"),
        Vec::<i64>::new()
    );
}
