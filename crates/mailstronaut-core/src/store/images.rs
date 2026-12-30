//! Where images in mail are loaded from without asking each time.

use std::collections::BTreeSet;

use rusqlite::params;

use super::{Error, Store};

/// Longer than any address or name of a website.
const LONGEST: usize = 320;

impl Store {
    /// The addresses of senders and the names of websites that the reader allowed.
    ///
    /// # Errors
    /// Reports storage failures.
    pub fn image_sources(&self) -> Result<BTreeSet<String>, Error> {
        let mut sources = self
            .connection
            .prepare_cached("SELECT source FROM image_sources")?;
        let sources = sources.query_map([], |row| row.get(0))?;
        Ok(sources.collect::<Result<_, _>>()?)
    }

    /// Allow a sender or a website, or no longer.
    ///
    /// # Errors
    /// Rejects what can be neither, and reports storage failures.
    pub fn allow_images(&self, source: &str, allowed: bool) -> Result<(), Error> {
        if source.is_empty() || source.len() > LONGEST || source.chars().any(char::is_control) {
            return Err(Error::InvalidInput);
        }
        let change = if allowed {
            "INSERT OR IGNORE INTO image_sources(source) VALUES(?1)"
        } else {
            "DELETE FROM image_sources WHERE source=?1"
        };
        self.connection.execute(change, params![source])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_allowed_is_kept_until_it_is_taken_back() {
        let root = tempfile::tempdir().expect("profile");
        let store = Store::open(root.path()).expect("open");
        assert!(store.image_sources().expect("none").is_empty());
        for source in ["news@example.test", "example.test", "news@example.test"] {
            store.allow_images(source, true).expect("allow");
        }
        for nothing in ["", "a\nb", &"a".repeat(LONGEST + 1)] {
            store.allow_images(nothing, true).expect_err("refused");
        }
        drop(store);
        let store = Store::open(root.path()).expect("open again");
        let kept = store.image_sources().expect("kept");
        assert!(kept.iter().eq(["example.test", "news@example.test"]));
        store.allow_images("example.test", false).expect("forbid");
        let kept = store.image_sources().expect("kept");
        assert!(kept.iter().eq(["news@example.test"]));
    }
}
