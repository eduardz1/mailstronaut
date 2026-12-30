//! Which folders a pass can leave out, because nothing happened in them since the last one.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use mailstronaut_core::sync::REWALK_SECONDS;
use mailstronaut_mail::imap::Glance;

/// What the passes over one account know of each other.
#[derive(Default)]
pub struct Rounds {
    /// The folder on the screen, which every pass looks at.
    pub open: Option<String>,
    folders: HashMap<String, Looked>,
}

struct Looked {
    glance: Glance,
    /// When its history was last found to be complete.
    complete: Option<Instant>,
}

impl Rounds {
    /// Whether the folder is as it was at the last look. Where a server does not count changes, a
    /// star given elsewhere may be missing, which the reader's `own` folders can wait for.
    pub(super) fn is_known(&self, folder: &str, glance: Glance, own: bool) -> bool {
        let looked = self.folders.get(folder);
        looked.is_some_and(|looked| looked.glance == glance && (own || glance.shows_marks()))
    }

    /// The newest mail was looked at, and the folder looked like this before.
    pub(super) fn looked(&mut self, folder: &str, glance: Glance) {
        let looked = Looked {
            glance,
            complete: None,
        };
        self.folders.insert(folder.to_owned(), looked);
    }

    pub(super) fn completed(&mut self, folder: &str) {
        if let Some(looked) = self.folders.get_mut(folder) {
            looked.complete = Some(Instant::now());
        }
    }

    /// Whether nothing is left to do in its history for now.
    pub(super) fn is_complete(&self, folder: &str) -> bool {
        let rest = Duration::from_secs(REWALK_SECONDS.unsigned_abs());
        let looked = self.folders.get(folder);
        looked
            .and_then(|looked| looked.complete)
            .is_some_and(|since| since.elapsed() < rest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_rests_only_while_it_looks_the_same() {
        let mut rounds = Rounds::default();
        let glance = Glance::default();
        assert!(!rounds.is_known("lists", glance, true), "never looked at");
        rounds.looked("lists", glance);
        assert!(rounds.is_known("lists", glance, true));
        assert!(
            !rounds.is_known("lists", glance, false),
            "a star may have changed unnoticed"
        );
        assert!(!rounds.is_complete("lists"));
        rounds.completed("lists");
        assert!(rounds.is_complete("lists"));
        // Something new begins again, as there may be a gap below it.
        rounds.looked("lists", glance);
        assert!(!rounds.is_complete("lists"));
    }
}
