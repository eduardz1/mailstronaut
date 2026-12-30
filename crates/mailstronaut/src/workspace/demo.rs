//! What `--demo` shows: made-up mail, without accounts or network.

use gpui::{Context, Window};

use super::Workspace;
use crate::mailbox::Row;

impl Workspace {
    pub(super) fn init_demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status = "Synthetic preview · no accounts or network".into();
        let rows: Vec<_> = [
            (
                "The Mailstronaut team",
                "Welcome aboard",
                "Your mail will be here.",
            ),
            (
                "Doctoral school",
                "Réinscription en doctorat",
                "Synthetic example, no personal data.",
            ),
            (
                "Design notes",
                "A calmer inbox",
                "Built with standard GPUI Kit components.",
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(id, (sender, subject, preview))| Row {
            account: "Demo".into(),
            id: i64::try_from(id).unwrap_or_default(),
            conversation: None,
            sender: sender.into(),
            address: None,
            recipients: None,
            subject: subject.into(),
            preview: preview.into(),
            unread: 1,
            messages: 1,
            received_at: 1_700_000_000,
            seen: false,
            starred: false,
            files: false,
            expires_at: None,
            source: None,
        })
        .collect();
        if let Some(row) = rows.first().cloned() {
            self.open(row, window, cx);
        }
        self.list.update(cx, |list, cx| {
            crate::mailbox::replace(list, rows, window, cx);
        });
    }
}
