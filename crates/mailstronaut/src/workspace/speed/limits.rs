//! How much work each thing may cost: the one place to change when it has to cost more.
//!
//! The check prints what it counted in the form of the lines below. The numbers do not depend on how
//! fast a computer is, only on how many frames it shows of a movement, and a slow one shows fewer.
//! Each limit is what was counted, and about a third more where movements are in it. If the check
//! fails, look first at what is drawn or asked for more often than before. Raise a limit only for a
//! change that is worth it, and say in the commit what it gives for that.

use crate::counts::Counts;

/// What [`LIMITS`] has in its columns, in the order of [`crate::counts::Count`].
pub const NAMES: [&str; 10] = [
    "drawings of the window",
    "drawings of the folders",
    "drawings of the search field",
    "drawings of the list",
    "drawings of the rows behind a message",
    "drawings of the message",
    "rows",
    "pages painted",
    "new strips of a page",
    "statements of the database",
];

/// Each step with its counts, and how long the thread of the window may work for it, measured in
/// yardsticks: a sum that takes this computer about 2 ms. That is three times what was seen, for
/// what the counts do not show, and only holds for a build for speed.
#[rustfmt::skip]
pub const LIMITS: [(&str, Counts, f64); 14] = [
    // It turns a wheel until all mail can be searched, for as long as that takes. All 2,000 messages
    // are older than a month, and each is looked through once for a day that is still ahead.
    ("start",                [240, 240, 240, 240, 0,   0, 5800, 0,  0, 11000], 1200.),
    ("scroll the list",      [100,   4,   3, 100, 0,   0, 2500, 0,  0,   10],  600.),
    ("point at rows",        [ 30,   2,   2,  30, 0,   0,  720, 0,  0,    5],  150.),
    ("choose rows",          [110,  30,  30, 110, 0,   0, 2650, 0,  0,    5],  600.),
    // It is read from then on, and the number of unread mail beside its folder turns over.
    ("open a message",       [ 80,  25,  10,  80, 5,  40, 1400, 3, 14,   40],  400.),
    // The list beside it stands still.
    ("scroll a message",     [100,   2,   2,   2, 0, 100,   50, 6, 24,    5],  350.),
    ("open the next one",    [ 85,  25,  10,  80, 3,  80, 1400, 3, 14,   40],  400.),
    ("change the window",    [100,  50,  50, 100, 3,  50, 1900, 5, 28,    5],  450.),
    ("close it",             [ 80,  20,  20,  80, 3,   5, 1900, 2,  3,    5],  400.),
    // The words are typed at once, and looked for once.
    ("search",               [100,   8,  40,  80, 0,   0, 1900, 0,  0,  500],  400.),
    ("leave the search",     [ 60,   5,  10,  60, 0,   0, 1400, 0,  0,   15],  150.),
    ("begin to write",       [ 30,   8,   3,   3, 0,   0,   75, 0,  0,   12],  100.),
    // Drafts are saved while one writes, more often the longer it takes.
    ("write",                [150,  45,   3,   3, 0,   0,   75, 0,  0,  350],  350.),
    ("go back to the inbox", [ 60,   8,   8,  60, 0,   0, 1400, 0,  0,   15],  100.),
];

/// Rows made for one drawing of the list: those in view and a few around them, of the hundred that
/// are in memory and the 2,000 that there are.
pub const ROWS_AT_ONCE: u64 = 26;

/// Rows in memory after the start, however many there are.
pub const ROWS_IN_MEMORY: usize = 100;

/// Milliseconds of work and pauses of all threads in a second with nothing to do. There may be no
/// frames then at all.
pub const IDLE: (f64, u64) = (10., 40);

/// Our own memory in MiB after 180 messages were read, with the 40 or so of the graphics card that
/// is only software here, and how much of it may have come with the last 120.
pub const MEMORY: (u64, u64) = (260, 25);
