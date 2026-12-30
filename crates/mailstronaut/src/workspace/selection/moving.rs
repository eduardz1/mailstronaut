//! Moving conversations, and taking that back.

use crate::mailbox::Row;
use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    Sizable as _, WindowExt as _,
    button::Button,
    h_flex,
    notification::{Notification, NotificationType},
};
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, WeakEntity, Window,
    prelude::FluentBuilder as _,
};
use mailstronaut_core::{
    store::{self, browse::Scope, folders::FolderRole, moves::Source},
    worker::Error,
};

use super::super::{UNDO_GRACE, View, Workspace};
use super::conversations;
use crate::{
    notices::{notice, say, words},
    rules::editor::Start,
};

/// A move that a rule could make for all mail like it.
#[derive(Clone)]
pub(in crate::workspace) struct Always {
    account: String,
    message: i64,
    folder: String,
}

/// What can be taken back for a moment.
#[derive(Clone)]
pub(in crate::workspace) enum Undo {
    /// The moves of these conversations.
    Moves(Vec<(String, i64)>),
    /// What rules moved in an account.
    Sorting(String, Vec<i64>),
}

/// What became of the mail, and a rule for the next.
fn offer(
    message: &str,
    always: &Always,
    workspace: &WeakEntity<Workspace>,
    cx: &Context<Notification>,
) -> AnyElement {
    let (always, workspace) = (always.clone(), workspace.clone());
    h_flex()
        .gap_3()
        .child(words(message.to_owned().into()))
        .child(
            Button::new("always-move")
                .small()
                .outline()
                .label("Always do this…")
                .on_click(cx.listener(move |notice, _, window, cx| {
                    notice.dismiss(window, cx);
                    let start = Start::Message(always.message, Some(always.folder.clone()));
                    _ = workspace.update(cx, |this, cx| {
                        this.edit_rule(&always.account, start, window, cx);
                    });
                })),
        )
        .into_any_element()
}

impl Workspace {
    /// Whether all mail that is shown lies in Junk.
    pub(in crate::workspace) fn shows_junk(&self) -> bool {
        self.scope == Scope::Junk
            || self
                .shown_folder()
                .is_some_and(|folder| folder.role == Some(FolderRole::Junk))
    }

    /// What can be said of the mail that is shown: that it is junk, or in Junk that it is not.
    pub(in crate::workspace) fn verdict(&self) -> (AssetIcon, &'static str) {
        if self.shows_junk() {
            (AssetIcon::Inbox, "Not junk")
        } else {
            (AssetIcon::Ban, "Move to Junk")
        }
    }

    /// Say that this is junk, or in Junk that it is not. The server learns from where it is put.
    pub(in crate::workspace) fn judge(
        &self,
        rows: Vec<Row>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.shows_junk() {
            return self.move_to_role(rows, FolderRole::Junk, window, cx);
        }
        let inbox = |row: Row| {
            let folder = self
                .account_folders(&row.account)
                .find(|folder| folder.inbox)?;
            let name = folder.name.clone();
            Some((row, name))
        };
        let moves = rows.into_iter().filter_map(inbox).collect();
        self.move_rows(moves, "Inbox".to_owned(), window, cx);
    }

    pub(in crate::workspace) fn move_to_role(
        &self,
        rows: Vec<Row>,
        role: FolderRole,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut moves = Vec::new();
        let mut missing = None;
        let mut there = false;
        for row in rows {
            let folder = self
                .account_folders(&row.account)
                .find(|folder| folder.role == Some(role));
            if let (Scope::Folder { folder: shown, .. }, Some(folder)) = (&self.scope, folder)
                && folder.id == *shown
            {
                there = true;
                continue;
            }
            match folder.map(|folder| folder.name.clone()) {
                Some(folder) => moves.push((row, folder)),
                // The account's next connection creates it, beside its other folders.
                None if role == FolderRole::Archive => {
                    moves.push((row, store::moves::NEW_ARCHIVE.to_owned()));
                }
                None => missing = Some(row.account),
            }
        }
        if there {
            say(
                format!("This mail is already in {}.", role.label()),
                window,
                cx,
            );
        }
        if let Some(account) = missing {
            let message = format!(
                "{} has no {} folder. Set one in your Nix configuration.",
                self.account_name(&account),
                role.label()
            );
            say(message, window, cx);
        }
        self.move_rows(moves, role.label().to_owned(), window, cx);
    }

    /// Hide conversations now and report it with Undo. The server is told on the account's
    /// next cycle, and only copies in the current folder move.
    pub(in crate::workspace) fn move_rows(
        &self,
        requests: Vec<(Row, String)>,
        label: String,
        window: &Window,
        cx: &Context<Self>,
    ) {
        let Some(handle) = self.handle() else {
            return;
        };
        let source = |row: &Row| match &self.scope {
            Scope::Folder { folder, .. } => Source::Folder(*folder),
            Scope::Junk => self
                .junk()
                .find(|folder| folder.account == row.account)
                .map_or(Source::Anywhere, |folder| Source::Folder(folder.id)),
            Scope::Inbox => Source::Inbox,
            Scope::Account(_) | Scope::Kept => Source::Anywhere,
        };
        let requests: Vec<_> = requests
            .into_iter()
            .filter_map(|(row, folder)| {
                let context = self.mail_context(&row.account)?;
                let source = row.source.unwrap_or_else(|| source(&row));
                Some((row, source, folder, context))
            })
            .collect();
        if requests.is_empty() {
            return;
        }
        let always = self.sortable(&requests);
        let revision = self.declaration.revision();
        let generation = self.open.generation;
        // The list can be read again, and then without them, before all are on their way.
        let leaving: Vec<_> = requests.iter().map(|(row, ..)| row.clone()).collect();
        let rows = self.list.read(cx).delegate();
        let next = rows.neighbour(&leaving);
        let next = next.and_then(|place| rows.row(place)).cloned();
        // The hold is stored with the move: IDLE can start a sync pass at any moment, and
        // opening a message is usually what makes it happen. Undo is offered once all are
        // stored, which takes some seconds for a thousand.
        let hold = UNDO_GRACE.as_secs() + requests.len() as u64 / 200;
        let not_before = chrono::Utc::now()
            .timestamp()
            .saturating_add(i64::try_from(hold).unwrap_or(i64::MAX));
        let job = self.runtime.spawn(async move {
            let mut moved = Vec::new();
            let mut gone = None;
            for (row, source, folder, context) in requests {
                let queued = handle
                    .queue_move(
                        row.account.clone(),
                        row.id,
                        source,
                        folder,
                        context,
                        not_before,
                    )
                    .await;
                match queued {
                    Ok(_) => moved.push(row),
                    // It is there already, or another program was faster.
                    Err(error @ Error::MessageGone) => gone = Some(error),
                    // What was already hidden stays so, and Undo is offered for it.
                    Err(error) => return (moved, Some(error)),
                }
            }
            let gone = gone.filter(|_| moved.is_empty());
            (moved, gone)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if revision != this.declaration.revision() {
                    return;
                }
                let current = generation == this.open.generation;
                let (moved, failure) = result.map_or_else(
                    |_| (Vec::new(), Some("Unable to move this mail.".to_owned())),
                    |(moved, error)| (moved, error.map(|error| error.to_string())),
                );
                if !moved.is_empty() {
                    this.leave_moved(&moved, next, current, window, cx);
                    this.after_move(&moved, &label, always, window, cx);
                }
                if let Some(failure) = failure {
                    say(failure, window, cx);
                    this.reset_move_picker(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The message and the folder for a rule that does this by itself, after one conversation went from
    /// the inbox to a folder of the user's own.
    fn sortable(&self, requests: &[(Row, Source, String, String)]) -> Option<Always> {
        let [(row, _, name, _)] = requests else {
            return None;
        };
        let from_inbox = match &self.scope {
            Scope::Inbox | Scope::Account(_) => true,
            Scope::Folder { .. } => self.shown_folder().is_some_and(|folder| folder.inbox),
            Scope::Junk | Scope::Kept => false,
        };
        let mut folders = self.account_folders(&row.account);
        let folder = folders.find(|folder| folder.name == *name)?;
        let own = from_inbox && folder.role.is_none() && !folder.inbox;
        own.then(|| Always {
            account: row.account.clone(),
            message: row.id,
            folder: name.clone(),
        })
    }

    /// Go on to the next conversation when the open or highlighted one leaves the list, so
    /// that going through mail is one key at a time. After several, the next is only
    /// highlighted: nobody asked to read it.
    fn leave_moved(
        &mut self,
        moved: &[Row],
        next: Option<Row>,
        current: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let left = |row: &Row| {
            moved
                .iter()
                .any(|gone| gone.id == row.id || gone.same_group(row))
        };
        let list = self.list.read(cx);
        let rows = list.delegate();
        let place = rows.neighbour(moved);
        let row = place.and_then(|place| rows.row(place)).cloned().or(next);
        let highlighted = self.chosen(cx).iter().any(left);
        let open = current && self.open.row.as_ref().is_some_and(left);
        let next = match &self.open.row {
            Some(still) if moved.len() > 1 && !open => rows.place(still),
            _ => row.as_ref().and_then(|row| rows.place(row)),
        };
        if open || highlighted {
            self.list
                .update(cx, |list, cx| list.set_selected_index(next, window, cx));
        }
        if open {
            // The next one takes the place of this one, so the pane does not close between them.
            match row.filter(|_| moved.len() == 1 && self.view == View::Mail) {
                Some(row) => self.open(row, window, cx),
                None => self.retire_open(window, cx),
            }
        }
    }

    fn after_move(
        &mut self,
        moved: &[Row],
        label: &str,
        always: Option<Always>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_rows(window, cx);
        let message = if moved.len() == 1 {
            format!("Moved to {label}")
        } else {
            format!("{} moved to {label}", conversations(moved.len()))
        };
        let moved = moved.iter().map(|row| (row.account.clone(), row.id));
        let undo = Undo::Moves(moved.collect());
        Self::offer_undo(message, always, undo, window, cx);
    }

    /// Tell of a move and let it be taken back. The server is told once that is over.
    pub(in crate::workspace) fn offer_undo(
        message: String,
        always: Option<Always>,
        undo: Undo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Waking the account at once would claim the move before Undo could be pressed.
        let grace = cx.background_executor().timer(UNDO_GRACE);
        cx.spawn(async move |this, cx| {
            grace.await;
            _ = this.update(cx, |this, cx| {
                this.sync_session.read(cx).wake_all();
            });
        })
        .detach();
        let workspace = cx.entity().downgrade();
        let undoing = workspace.clone();
        window.push_notification(
            notice(NotificationType::Info, message.clone())
                .when_some(always, |notice, always| {
                    let workspace = workspace.clone();
                    notice.content(move |_, _, cx| offer(&message, &always, &workspace, cx))
                })
                .action(move |_, _, cx| {
                    let (workspace, undo) = (undoing.clone(), undo.clone());
                    Button::new("undo-move").label("Undo").on_click(cx.listener(
                        move |notification, _, window, cx| {
                            _ = workspace.update(cx, |this, cx| {
                                this.take_back(undo.clone(), window, cx);
                            });
                            notification.dismiss(window, cx);
                        },
                    ))
                })
                // `action` turns autohide off; Undo is only useful during the grace period.
                .autohide(true),
            cx,
        );
    }

    fn take_back(&self, undo: Undo, window: &Window, cx: &Context<Self>) {
        let Some(handle) = self.handle() else {
            return;
        };
        let job = self.runtime.spawn(async move {
            match undo {
                Undo::Moves(moved) => {
                    let mut late = false;
                    for (account, id) in moved {
                        late |= handle.undo_move(account, id).await.is_err();
                    }
                    late
                }
                Undo::Sorting(account, moved) => {
                    !handle.undo_sorting(account, moved).await.unwrap_or(false)
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let late = job.await.unwrap_or(true);
            _ = this.update_in(cx, |this, window, cx| {
                this.refresh_rows(window, cx);
                if late {
                    let text = "Too late to undo: the server already has this change.";
                    crate::notices::say(text, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}
