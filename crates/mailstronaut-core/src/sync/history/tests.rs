use super::{Fence, Pass, Plan, REWALK_SECONDS, plan};

const FENCE: Fence = Fence {
    uid_validity: 42,
    context: [9; 32],
    cap_days: None,
};

/// A pass 200 UIDs into a 300-message folder: `finished` decides whether it is done.
fn pass(finished_at: Option<i64>) -> Pass {
    Pass {
        uid_validity: 42,
        context: [9; 32],
        cap_days: None,
        next_before: finished_at.is_none().then_some(200),
        total: Some(300),
        reviewed: 100,
        finished_at,
        covered: 300,
    }
}

#[test]
fn a_partial_pass_resumes_exactly_where_it_stopped() {
    assert_eq!(
        plan(Some(pass(None)), FENCE, 300, 300, 0),
        Plan::Continue(pass(None))
    );
}

#[test]
fn a_new_folder_starts_from_its_newest_uid_with_a_total() {
    let fresh = Pass {
        next_before: Some(300),
        total: Some(300),
        reviewed: 0,
        ..pass(None)
    };
    assert_eq!(plan(None, FENCE, 300, 300, 0), Plan::Start(fresh));
}

#[test]
fn a_uid_reset_never_resumes_the_old_namespaces_cursor() {
    let reset = Fence {
        uid_validity: 43,
        ..FENCE
    };
    let restarted = Pass {
        uid_validity: 43,
        next_before: Some(500),
        total: Some(480),
        covered: 500,
        reviewed: 0,
        ..pass(None)
    };
    assert_eq!(
        plan(Some(pass(None)), reset, 500, 480, 0),
        Plan::Start(restarted)
    );
}

#[test]
fn a_changed_mailbox_context_or_age_cap_starts_again() {
    let other_account = Fence {
        context: [1; 32],
        ..FENCE
    };
    assert!(matches!(
        plan(Some(pass(None)), other_account, 300, 300, 0),
        Plan::Start(_)
    ));
    let narrowed = Fence {
        cap_days: Some(30),
        ..FENCE
    };
    assert!(matches!(
        plan(Some(pass(None)), narrowed, 300, 300, 0),
        Plan::Start(_)
    ));
}

#[test]
fn a_finished_pass_rests_until_the_rewalk_interval_has_passed() {
    let finished = pass(Some(1_000));
    assert_eq!(
        plan(Some(finished), FENCE, 300, 300, 1_000 + REWALK_SECONDS - 1),
        Plan::Rest(finished)
    );
    assert!(matches!(
        plan(Some(finished), FENCE, 300, 300, 1_000 + REWALK_SECONDS),
        Plan::Start(_)
    ));
}
