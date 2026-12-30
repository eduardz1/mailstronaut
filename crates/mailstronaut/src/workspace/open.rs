//! The one open message, as a single value, so that it can be put aside as a whole: what was
//! seen of it stays until the next one can be shown, or while its pane slides away.

use std::sync::Arc;

use gpui::Entity;
use mailstronaut_core::{mime::Projection, outline::Omitted, store::analysis::DeadlineCorrection};
use mailstronaut_priority::Analysis;

use super::{
    ReaderMode, Workspace, invitation::Meeting, translate::Reading, unsubscribe::Leaving,
    web_images::WebImages,
};
use crate::{conversation::Conversation, mailbox::Row};

pub(super) struct Open {
    /// Which opening this is. An answer to an earlier one is thrown away.
    pub(super) generation: u64,
    pub(super) row: Option<Row>,
    pub(super) conversation: Entity<Conversation>,
    pub(super) message: Option<Arc<Projection>>,
    /// What the message left on the server, if it is too large to keep.
    pub(super) omitted: Option<Omitted>,
    /// Why the message was or was not flagged, if it has been analyzed.
    pub(super) analysis: Option<Analysis>,
    pub(super) corrected: Option<DeadlineCorrection>,
    /// The meeting the message is about.
    pub(super) meeting: Option<Meeting>,
    pub(super) mode: ReaderMode,
    /// It could not be formatted, and is plain text instead.
    pub(super) unformatted: bool,
    /// Why there is no text.
    pub(super) body: String,
    pub(super) reading: Reading,
    pub(super) web_images: WebImages,
    pub(super) leaving: Leaving,
    /// Whether all of its header is shown.
    pub(super) headers: bool,
}

impl Open {
    pub(super) fn new(generation: u64, conversation: Entity<Conversation>) -> Self {
        Self {
            generation,
            row: None,
            conversation,
            message: None,
            omitted: None,
            analysis: None,
            corrected: None,
            meeting: None,
            mode: ReaderMode::Html,
            unformatted: false,
            body: String::new(),
            reading: Reading::default(),
            web_images: WebImages::default(),
            leaving: Leaving::Not,
            headers: false,
        }
    }
}

impl Workspace {
    /// Put the open message aside, and have none open.
    pub(super) fn put_aside(&mut self, conversation: Entity<Conversation>) -> Open {
        self.cancel_reader_requests();
        let next = Open::new(self.open.generation.wrapping_add(1), conversation);
        std::mem::replace(&mut self.open, next)
    }

    /// Draw something as if this message were still the open one.
    pub(super) fn as_if<T>(&mut self, open: &mut Open, draw: impl FnOnce(&Self) -> T) -> T {
        std::mem::swap(&mut self.open, open);
        let drawn = draw(self);
        std::mem::swap(&mut self.open, open);
        drawn
    }
}
