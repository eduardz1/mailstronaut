//! How often something was done, which is the same on every computer. Only the tests are built with
//! this; `workspace/speed.rs` compares it with what is allowed.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Clone, Copy)]
pub enum Count {
    /// Drawings of the window.
    Frame,
    /// Drawings of each part of it that is only drawn when it changed.
    Folders,
    Head,
    List,
    Before,
    Message,
    /// Rows made for a drawing of the list.
    Row,
    /// Pages painted by Blitz.
    Page,
    /// Pictures of a page that are new to the graphics card.
    Strip,
    /// Statements that the database ran.
    Statement,
}

pub type Counts = [u64; 10];

static COUNTS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];

pub fn add(count: Count) {
    COUNTS[count as usize].fetch_add(1, Relaxed);
}

/// All since the start, in the order of [`Count`].
pub fn all() -> Counts {
    COUNTS.each_ref().map(|count| count.load(Relaxed))
}
