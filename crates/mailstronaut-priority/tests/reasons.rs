//! What is said about why a message needs attention.

use mailstronaut_priority::{Input, Judged, Reason, Standing, analyze};

fn reasons(body: &str, standing: Standing, judged: Option<(f32, f32)>) -> Vec<Reason> {
    let input = Input {
        subject: "Failed pipeline",
        body: Some(body),
        direct: false,
        automated: false,
        known_sender: false,
        standing,
        judged: judged.map(|(task, alert)| Judged { task, alert }),
        authored: None,
        received_at: 1_790_000_000,
        zone: chrono_tz::UTC,
        max_ttl_hours: 168,
    };
    analyze(&input).reasons
}

#[test]
fn a_reason_is_only_told_if_something_speaks_for_it() {
    let failed = Standing::Unusual {
        bad: true,
        mailing: false,
    };
    // It is about what failed, even if the model sees a task in it.
    assert_eq!(
        reasons("The build broke.", failed, Some((0.4, 0.1))),
        [Reason::Problem, Reason::Unusual]
    );
    let good = Standing::Unusual {
        bad: false,
        mailing: false,
    };
    assert_eq!(
        reasons("The build ran.", good, Some((0.1, 0.05))),
        [Reason::Unusual]
    );
    let asked = "Could you look at it?";
    for judged in [None, Some((0.2, 0.1)), Some((0.6, 0.1))] {
        assert_eq!(
            reasons(asked, Standing::Open, judged),
            [Reason::ActionRequested]
        );
    }
    assert_eq!(reasons("Hello.", Standing::Open, Some((0.2, 0.1))), []);
}
