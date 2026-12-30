//! What the window says about syncing. Routine checks for mail are silent: only a long
//! download of older mail, something the user asked for, or a problem is worth showing.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use gpui::component::{
    Disableable as _, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    label::Label,
    progress::Progress,
    status_bar::StatusBar,
};
use gpui::{
    App, Context, ParentElement as _, Styled as _, Task, Window, div, prelude::FluentBuilder as _,
    px,
};

use mailstronaut_core::store::{browse::Scope, folders::Folder};

use super::{View, Workspace};
use crate::mail_sync::{Failure, Fetch, Update};

const ARRIVAL_INTERVAL: Duration = Duration::from_millis(700);

/// What this window knows about its accounts' syncing.
#[derive(Default)]
pub(super) struct Status {
    pub(super) running: BTreeSet<String>,
    /// Accounts downloading older mail, kept between the cycles which do so in turns.
    history: BTreeMap<String, Fetch>,
    paused: BTreeSet<String>,
    /// Accounts whose last pass had to leave out a folder.
    partial: BTreeSet<String>,
    pub(super) errors: BTreeMap<String, Failure>,
    /// The user asked for the sync in progress, so it deserves an indicator.
    pub(super) requested: bool,
    /// Folders which had never been fetched to their beginning when the list was last read.
    pub(super) unfetched: Vec<i64>,
    updated: String,
    arrivals: Option<Task<()>>,
}

impl Workspace {
    pub(super) fn sync_update(&mut self, update: Update, window: &Window, cx: &mut Context<Self>) {
        match update {
            Update::Started(account) => {
                self.sync.running.insert(account);
                if self.sync.requested && self.list.read(cx).delegate().missing {
                    self.refresh_rows(window, cx);
                }
            }
            Update::Arrived => {
                // Mail can be searched while a new account still fetches the rest.
                self.wake_cache_indexes(cx);
                self.show_arrivals(window, cx);
                return;
            }
            Update::Progress(account, progress) => {
                if self.sync.paused.contains(&account) {
                    progress.cancel.cancel();
                } else if self.sync.running.contains(&account) {
                    // Mail is arriving, so what stopped the last attempt is over.
                    self.sync.errors.remove(&account);
                    self.sync.history.insert(account, progress);
                }
            }
            Update::Cancelled(account) => {
                self.sync.history.remove(&account);
                self.finish_sync(&account, cx);
                self.refresh_rows(window, cx);
            }
            Update::Finished(account, result) => {
                match result {
                    Ok(cycle) => {
                        // The next cycle continues in a moment, so its progress stays in view.
                        if !cycle.unfinished {
                            self.sync.history.remove(&account);
                        }
                        if cycle.folder_failure.is_some() || cycle.withheld {
                            self.sync.partial.insert(account.clone());
                        } else {
                            self.sync.partial.remove(&account);
                        }
                        self.report_changes(&account, cycle.move_failure, cycle.mark_failure);
                        self.sync.updated = chrono::Local::now().format("%H:%M").to_string();
                        if cycle.downloaded > 0
                            || cycle.refreshed > 0
                            || cycle.actions > 0
                            || cycle.move_failure.is_some()
                            || self.list.read(cx).delegate().fetching
                        {
                            self.refresh_rows(window, cx);
                        }
                    }
                    Err(error) => {
                        self.sync.history.remove(&account);
                        self.sync.errors.insert(account.clone(), error);
                        // Whatever failed, the pass may have put a hidden message back.
                        self.refresh_rows(window, cx);
                    }
                }
                self.finish_sync(&account, cx);
            }
        }
        cx.notify();
    }

    fn finish_sync(&mut self, account: &str, cx: &Context<Self>) {
        self.sync.running.remove(account);
        self.sync.requested &= !self.sync.running.is_empty();
        self.wake_cache_indexes(cx);
    }

    /// Whether mail of the place that is shown has never been fetched, and whether it is on its
    /// way.
    pub(super) fn awaited(&self, cx: &App) -> (bool, bool) {
        let automatic = self.sync_session.read(cx).automatic();
        let coming = |account: &String| {
            let running = self.sync.running.contains(account);
            // What stopped it before may be over when the reader asks for another try.
            let hopeful = !self.sync.errors.contains_key(account) || self.sync.requested && running;
            hopeful && !self.sync.paused.contains(account) && (automatic || running)
        };
        (self.is_unfetched(|_| true), self.is_unfetched(coming))
    }

    /// Whether nothing was fetched yet for the place that is shown, and this holds for each of
    /// its accounts.
    fn is_unfetched(&self, holds: impl Fn(&String) -> bool) -> bool {
        let unfetched =
            |folder: &Folder| holds(&folder.account) && self.sync.unfetched.contains(&folder.id);
        // An account whose folders are not known yet has an inbox all the same.
        let inbox = |account: &String| {
            let mut folders = self.account_folders(account);
            let inbox = folders.find(|folder| folder.inbox);
            inbox.map_or_else(|| holds(account), unfetched)
        };
        match &self.scope {
            Scope::Inbox | Scope::Kept => {
                !self.accounts.is_empty() && self.accounts.iter().all(inbox)
            }
            Scope::Account(account) => inbox(account),
            Scope::Folder { .. } => self.shown_folder().is_some_and(unfetched),
            Scope::Junk => self.junk().next().is_some() && self.junk().all(unfetched),
        }
    }

    /// New mail appears as soon as it is saved, at most once per interval: one arrival is
    /// often followed by more, and each look at the mailbox has a cost.
    fn show_arrivals(&mut self, window: &Window, cx: &Context<Self>) {
        if self.sync.arrivals.is_some() {
            return;
        }
        self.sync.arrivals = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(ARRIVAL_INTERVAL).await;
                let shown = this.update_in(cx, |this, window, cx| {
                    // A look in progress must finish: starting over could go on forever.
                    if this.list.read(cx).delegate().loading {
                        return false;
                    }
                    this.sync.arrivals = None;
                    this.refresh_rows(window, cx);
                    true
                });
                if !matches!(shown, Ok(false)) {
                    return;
                }
            }
        }));
    }

    pub(super) fn sync_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh(window, cx);
        self.sync.paused.clear();
        self.sync.requested = !self.accounts.is_empty();
        self.sync_session.read(cx).sync_all();
        cx.notify();
    }

    pub(super) fn account_name(&self, account: &str) -> String {
        self.declaration
            .active()
            .and_then(|config| config.account(account))
            .map_or_else(|| account.to_owned(), |item| self.account_label(item))
    }

    /// When mail was last looked for, as a person says it.
    pub(super) fn updated(&self) -> Option<String> {
        (!self.sync.updated.is_empty()).then(|| format!("Updated {}", self.sync.updated))
    }

    /// Below everything, only while there is something to say. When mail was last looked for is
    /// below the folders, and in the tooltip of the button that looks again.
    pub(super) fn status_line(&self, cx: &Context<Self>) -> Option<StatusBar> {
        // The composer says what became of the draft in a line of its own.
        if self.view == View::Compose {
            return None;
        }
        let queued = self
            .words
            .as_ref()
            .map_or(0, crate::mail_search::MailSearch::queued);
        let reading = queued > 0 && self.view == View::Mail && !self.query.trim().is_empty();
        let history = self.history_line(cx);
        // One of the two that goes on is enough to look at.
        let alone = self.sync.history.is_empty();
        let older = alone.then(|| self.reading_line(cx)).flatten();
        let status = self.status.clone();
        let busy = reading || history.is_some() || older.is_some();
        if status.is_empty() && !busy && self.sync.partial.is_empty() {
            return None;
        }
        Some(
            StatusBar::new()
                .px_4()
                .text_xs()
                .left(Label::new(status))
                .when(reading, |bar| {
                    bar.left(Label::new(format!(
                        "Search is still reading {queued} messages"
                    )))
                })
                .children(self.sync.partial.iter().take(1).map(|account| {
                    Label::new(format!(
                        "{}: some folders could not be updated. Trying again soon.",
                        self.account_name(account)
                    ))
                }))
                .children(history)
                .children(older),
        )
    }

    /// One line, however many accounts are downloading, so that nothing moves around.
    fn history_line(&self, cx: &Context<Self>) -> Option<gpui::Div> {
        if let Some((account, fetch)) = self.sync.history.iter().next() {
            let (label, percent) = history_label(&self.account_name(account), fetch);
            let (account, cancel) = (account.clone(), fetch.cancel.clone());
            return Some(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new(label.clone()))
                    .child(
                        Progress::new("history-progress")
                            .w(px(120.))
                            .accessibility_label(label)
                            .value(percent),
                    )
                    .child(
                        Button::new("pause-history")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Pause)
                            .accessibility_label("Pause downloading older mail")
                            .tooltip("Pause downloading older mail")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cancel.cancel();
                                this.sync.history.remove(&account);
                                this.sync.paused.insert(account.clone());
                                cx.notify();
                            })),
                    ),
            );
        }
        let account = self.sync.paused.iter().next()?;
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(Label::new(format!(
                    "{}: older mail paused",
                    self.account_name(account)
                )))
                .child(
                    Button::new("resume-history")
                        .ghost()
                        .xsmall()
                        .label("Resume")
                        .disabled(self.sync.requested)
                        .on_click(cx.listener(|this, _, window, cx| this.sync_now(window, cx))),
                ),
        )
    }
}

fn history_label(account: &str, fetch: &Fetch) -> (String, f32) {
    let folder = mailstronaut_core::store::folders::folder_title(&fetch.folder);
    let Some(total) = fetch.total.filter(|total| *total > 0) else {
        return (format!("Downloading older mail · {account} · {folder}"), 0.);
    };
    let completed = fetch.completed.min(total);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "A bounded percentage is sufficient precision for the progress indicator"
    )]
    let percent = (100.0 * f64::from(completed) / f64::from(total)) as f32;
    (
        format!("Downloading older mail · {account} · {folder} · {completed} of {total}"),
        percent,
    )
}

#[cfg(test)]
mod tests {
    use super::{Fetch, history_label};
    use tokio_util::sync::CancellationToken;

    #[test]
    fn history_says_how_far_it_is_once_the_server_has_said_how_much_there_is() {
        let mut fetch = Fetch {
            folder: "INBOX".into(),
            completed: 7,
            total: None,
            cancel: CancellationToken::new(),
        };
        assert_eq!(
            history_label("icloud", &fetch),
            ("Downloading older mail · icloud · Inbox".into(), 0.)
        );
        fetch.total = Some(10);
        assert_eq!(
            history_label("icloud", &fetch),
            (
                "Downloading older mail · icloud · Inbox · 7 of 10".into(),
                70.
            )
        );
    }
}
