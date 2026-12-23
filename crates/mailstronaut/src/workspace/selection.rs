//! Acting on conversations of the list: one, or several chosen together.

use gpui::assets::IconName as AssetIcon;
use gpui::base::StyledExt as _;
use gpui::component::{
    ActiveTheme as _, IconName, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    label::Label,
    notification::{Notification, NotificationDelivery},
    toolbar::Toolbar,
};
use gpui::{
    AnyElement, App, Context, Focusable as _, IntoElement as _, ParentElement as _, Styled as _,
    Window, div, px,
};
use mailstronaut_core::{
    store::{self, browse::Scope, mailbox::FolderRole},
    worker::{Error, Handle},
};
use mailstronaut_mail::imap::FlagChange;

use super::{UNDO_GRACE, View, Workspace};
use crate::mailbox::{Row, RowAction};

/// How much of a conversation a mark is for.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Extent {
    /// The one message that is open.
    Message,
    /// All that a row of the list stands for.
    Conversation,
}

/// Mark a message. Reading a conversation reads every message in it, while leaving it unread or
/// starring it needs only its newest.
async fn mark(
    handle: &Handle,
    row: &Row,
    extent: Extent,
    flag: FlagChange,
    desired: bool,
    context: String,
) -> Result<(), Error> {
    let mut messages = Vec::new();
    if extent == Extent::Conversation && flag == FlagChange::Seen && desired && row.messages > 1 {
        let members = handle
            .conversation_messages(row.account.clone(), row.id)
            .await?;
        messages.extend(
            members
                .iter()
                .filter(|other| !other.seen)
                .map(|other| other.id),
        );
    }
    if messages.is_empty() {
        messages.push(row.id);
    }
    for message in messages {
        handle
            .set_flag(row.account.clone(), message, flag, desired, context.clone())
            .await?;
    }
    Ok(())
}

fn conversations(count: usize) -> String {
    if count == 1 {
        "1 conversation".into()
    } else {
        format!("{count} conversations")
    }
}

impl Workspace {
    /// The rows chosen in the list, from the top. A single one is only highlighted.
    pub(super) fn chosen(&self, cx: &App) -> Vec<Row> {
        let list = self.list.read(cx);
        list.selected_indices(cx)
            .into_iter()
            .filter_map(|place| list.delegate().row(place).cloned())
            .collect()
    }

    /// What a key acts on: every chosen row, the highlighted row while the list has the
    /// keyboard, and the open message otherwise.
    pub(super) fn commanded(&self, window: &Window, cx: &App) -> Vec<Row> {
        if self.view != View::Inbox || self.composer.read(cx).is_focused(window, cx) {
            return Vec::new();
        }
        let chosen = self.chosen(cx);
        if chosen.len() > 1 {
            return chosen;
        }
        let list = self.list.read(cx);
        list.selected_index()
            .filter(|_| list.focus_handle(cx).is_focused(window))
            .and_then(|place| list.delegate().row(place))
            .or(self.selected.as_ref())
            .cloned()
            .into_iter()
            .collect()
    }

    pub(super) fn toggle_commanded(
        &mut self,
        flag: FlagChange,
        window: &Window,
        cx: &Context<Self>,
    ) {
        let rows = self.commanded(window, cx);
        if let [row] = &rows[..]
            && self.selected.as_ref().is_some_and(|open| open.id == row.id)
        {
            self.toggle_flag(flag, window, cx);
        } else {
            self.toggle_rows(rows, flag, window, cx);
        }
    }

    /// One mark for all of them: it is taken away only when every one has it.
    fn toggle_rows(
        &mut self,
        rows: Vec<Row>,
        flag: FlagChange,
        window: &Window,
        cx: &Context<Self>,
    ) {
        let desired = rows.iter().any(|row| match flag {
            FlagChange::Seen => row.unread > 0,
            FlagChange::Starred => !row.starred,
        });
        self.mark_rows(rows, Extent::Conversation, flag, desired, window, cx);
    }

    /// An explicit toggle stays until the next explicit open: the read gate is spent,
    /// so refreshing or reselecting this message cannot mark it read again.
    pub(super) fn toggle_flag(&mut self, flag: FlagChange, window: &Window, cx: &Context<Self>) {
        let Some(row) = &self.selected else {
            return;
        };
        let desired = match flag {
            FlagChange::Seen => !row.seen,
            FlagChange::Starred => !row.starred,
        };
        self.mark_open(flag, desired, window, cx);
    }

    pub(super) fn mark_open(
        &mut self,
        flag: FlagChange,
        desired: bool,
        window: &Window,
        cx: &Context<Self>,
    ) {
        if let Some(row) = self.selected.clone() {
            self.mark_rows(vec![row], Extent::Message, flag, desired, window, cx);
        }
    }

    fn show_mark(&mut self, rows: &[Row], flag: FlagChange, desired: bool) {
        if let Some(open) = &mut self.selected
            && rows
                .iter()
                .any(|row| row.account == open.account && row.id == open.id)
        {
            match flag {
                FlagChange::Seen => open.seen = desired,
                FlagChange::Starred => open.starred = desired,
            }
        }
    }

    fn mark_rows(
        &mut self,
        rows: Vec<Row>,
        extent: Extent,
        flag: FlagChange,
        desired: bool,
        window: &Window,
        cx: &Context<Self>,
    ) {
        let Some(handle) = self.handle() else {
            return;
        };
        let rows: Vec<_> = rows
            .into_iter()
            .filter_map(|row| {
                self.mail_context(&row.account)
                    .map(|context| (row, context))
            })
            .collect();
        let shown: Vec<_> = rows.iter().map(|(row, _)| row.clone()).collect();
        self.show_mark(&shown, flag, desired);
        let revision = self.declaration.revision();
        let job = self.runtime.spawn(async move {
            for (row, context) in rows {
                mark(&handle, &row, extent, flag, desired, context).await?;
            }
            Ok::<_, Error>(())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if revision != this.declaration.revision() {
                    return;
                }
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        this.status = error.to_string();
                        this.show_mark(&shown, flag, !desired);
                    }
                    Err(_) => this.status = "Unable to save the message's state.".into(),
                }
                this.refresh_rows(window, cx);
                this.conversation
                    .update(cx, |conversation, cx| conversation.refresh(window, cx));
                // Changes reach the server on the account's next cycle.
                this.sync_session.read(cx).wake_all();
                cx.notify();
            });
        })
        .detach();
    }

    fn mail_context(&self, account: &str) -> Option<String> {
        let config = self.declaration.active()?;
        let account = config.accounts.iter().find(|item| item.id == account)?;
        store::flags::context(account).ok()
    }

    /// A row's own menu acts on everything chosen when the row is part of it.
    pub(super) fn row_action(
        &mut self,
        target: &Row,
        action: RowAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.list.read(cx).delegate().current(target).cloned() else {
            return;
        };
        let chosen = self.chosen(cx);
        let rows = if chosen.len() > 1 && chosen.iter().any(|other| other.same_group(&row)) {
            chosen
        } else {
            vec![row.clone()]
        };
        match action {
            RowAction::Open => {
                self.choose_only(&row, window, cx);
                self.open(row, window, cx);
            }
            RowAction::Flag(flag, desired) => {
                self.mark_rows(rows, Extent::Conversation, flag, desired, window, cx);
            }
            RowAction::Move(role) => self.move_to_role(rows, role, window, cx),
        }
    }

    fn choose_only(&self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        self.list.update(cx, |list, cx| {
            let place = list.delegate().place(row);
            list.set_selected_index(place, window, cx);
        });
    }

    /// Go back from several rows to the open one. False if there were not several.
    pub(super) fn leave_choice(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.chosen(cx).len() < 2 {
            return false;
        }
        let open = self.selected.clone();
        self.list.update(cx, |list, cx| {
            let place = open.and_then(|open| list.delegate().place(&open));
            list.set_selected_index(place, window, cx);
        });
        true
    }

    pub(super) fn move_to_role(
        &mut self,
        rows: Vec<Row>,
        role: FolderRole,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let mut moves = Vec::new();
        let mut missing = None;
        for row in rows {
            let folder = self
                .account_folders(&row.account)
                .find(|folder| folder.role == Some(role))
                .map(|folder| folder.name.clone());
            match folder {
                Some(folder) => moves.push((row, folder)),
                // The account's next connection creates it, beside its other folders.
                None if role == FolderRole::Archive => {
                    moves.push((row, store::moves::NEW_ARCHIVE.to_owned()));
                }
                None => missing = Some(row.account),
            }
        }
        if let Some(account) = missing {
            let message = format!(
                "{account} has no {} folder. Set one in your Nix configuration.",
                role.label()
            );
            self.reader_notice.clone_from(&message);
            self.status = message;
            cx.notify();
        }
        self.move_rows(moves, role.label().to_owned(), window, cx);
    }

    /// Hide conversations now and report it with Undo. The server is told on the account's
    /// next cycle, and only copies in the current folder move.
    pub(super) fn move_rows(
        &self,
        requests: Vec<(Row, String)>,
        label: String,
        window: &Window,
        cx: &Context<Self>,
    ) {
        let Some(handle) = self.handle() else {
            return;
        };
        let requests: Vec<_> = requests
            .into_iter()
            .filter_map(|(row, folder)| {
                let context = self.mail_context(&row.account)?;
                Some((row, folder, context))
            })
            .collect();
        if requests.is_empty() {
            return;
        }
        let source = match &self.scope {
            Scope::Folder { folder, .. } => Some(*folder),
            _ => None,
        };
        let revision = self.declaration.revision();
        let generation = self.reading_generation;
        // The hold is stored with the move: IDLE can start a sync pass at any moment, and
        // opening a message is usually what makes it happen.
        let not_before = chrono::Utc::now()
            .timestamp()
            .saturating_add(i64::try_from(UNDO_GRACE.as_secs()).unwrap_or(i64::MAX));
        let job = self.runtime.spawn(async move {
            let mut moved = Vec::new();
            for (row, folder, context) in requests {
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
                    // What was already hidden stays so, and Undo is offered for it.
                    Err(error) => return (moved, Some(error)),
                }
            }
            (moved, None)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if revision != this.declaration.revision() {
                    return;
                }
                let current = generation == this.reading_generation;
                let (moved, failure) = result.map_or_else(
                    |_| (Vec::new(), Some("Unable to move this mail.".to_owned())),
                    |(moved, error)| (moved, error.map(|error| error.to_string())),
                );
                if !moved.is_empty() {
                    this.leave_moved(&moved, current, window, cx);
                    this.after_move(&moved, &label, window, cx);
                }
                if let Some(failure) = failure {
                    this.reader_notice.clone_from(&failure);
                    this.status = failure;
                    this.reset_move_picker(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Go on to the next conversation when the open or highlighted one leaves the list, so
    /// that going through mail is one key at a time. After several, the next is only
    /// highlighted: nobody asked to read it.
    fn leave_moved(
        &mut self,
        moved: &[Row],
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
        let next = rows.neighbour(moved);
        let row = next.and_then(|place| rows.row(place)).cloned();
        let highlighted = self.chosen(cx).iter().any(left);
        let open = current && self.selected.as_ref().is_some_and(left);
        let next = match &self.selected {
            Some(still) if moved.len() > 1 && !open => rows.place(still),
            _ => next,
        };
        if open || highlighted {
            self.list
                .update(cx, |list, cx| list.set_selected_index(next, window, cx));
        }
        if open {
            self.retire_open(window, cx);
            if let Some(row) = row.filter(|_| moved.len() == 1 && self.view == View::Inbox) {
                self.open(row, window, cx);
            }
        }
    }

    fn after_move(
        &mut self,
        moved: &[Row],
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_rows(window, cx);
        // Waking the account at once would claim the move before Undo could be pressed.
        let grace = cx.background_executor().timer(UNDO_GRACE);
        cx.spawn(async move |this, cx| {
            grace.await;
            _ = this.update(cx, |this, cx| {
                this.sync_session.read(cx).wake_all();
            });
        })
        .detach();
        let message = if moved.len() == 1 {
            format!("Moved to {label}")
        } else {
            format!("{} moved to {label}", conversations(moved.len()))
        };
        let undo: Vec<_> = moved
            .iter()
            .map(|row| (row.account.clone(), row.id))
            .collect();
        let workspace = cx.entity().downgrade();
        window.push_notification(
            Notification::info(message)
                .delivery(NotificationDelivery::InApp)
                .action(move |_, _, cx| {
                    let (workspace, undo) = (workspace.clone(), undo.clone());
                    Button::new("undo-move").label("Undo").on_click(cx.listener(
                        move |notification, _, window, cx| {
                            _ = workspace.update(cx, |this, cx| {
                                this.undo_moves(undo.clone(), window, cx);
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

    fn undo_moves(&self, moved: Vec<(String, i64)>, window: &Window, cx: &Context<Self>) {
        let Some(handle) = self.handle() else {
            return;
        };
        let job = self.runtime.spawn(async move {
            let mut late = false;
            for (account, id) in moved {
                late |= handle.undo_move(account, id).await.is_err();
            }
            late
        });
        cx.spawn_in(window, async move |this, cx| {
            let late = job.await.unwrap_or(true);
            _ = this.update_in(cx, |this, window, cx| {
                this.refresh_rows(window, cx);
                if late {
                    this.status = "Too late to undo: the server already has this change.".into();
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What can be done with several chosen rows, below the list.
    pub(super) fn choice_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let rows = self.chosen(cx);
        if rows.len() < 2 {
            return None;
        }
        let button = |id: &'static str, icon: AssetIcon, name: &'static str, keys: &str| {
            Button::new(id)
                .ghost()
                .icon(icon)
                .accessibility_label(name)
                .tooltip(format!("{name}{keys}"))
        };
        let toggle = |flag: FlagChange| {
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window, cx| {
                let rows = this.chosen(cx);
                this.toggle_rows(rows, flag, window, cx);
            })
        };
        let relocate = |role: FolderRole| {
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, window, cx| {
                let rows = this.chosen(cx);
                this.move_to_role(rows, role, window, cx);
            })
        };
        let unread = rows.iter().any(|row| row.unread > 0);
        let starred = rows.iter().all(|row| row.starred);
        Some(
            Toolbar::new("choice-actions")
                .flex_none()
                .w_full()
                .h(px(48.))
                .pl_4()
                .pr_2()
                .border_t_1()
                .border_color(cx.theme().border)
                .with_size(gpui::component::Size::Medium)
                .content(
                    div().flex_1().min_w_0().child(
                        Label::new(format!("{} selected", rows.len()))
                            .text_sm()
                            .font_semibold()
                            .truncate(),
                    ),
                )
                .child(
                    button("choice-archive", AssetIcon::Archive, "Archive", " · Alt+E")
                        .on_click(relocate(FolderRole::Archive)),
                )
                .child(
                    button(
                        "choice-trash",
                        AssetIcon::Trash,
                        "Move to Trash",
                        " · Delete",
                    )
                    .on_click(relocate(FolderRole::Trash)),
                )
                // Its trigger would take all the free width by itself.
                .content(div().flex_none().child(self.move_picker_control()))
                .child(
                    if unread {
                        button("choice-read", AssetIcon::MailOpen, "Mark read", " · Alt+U")
                    } else {
                        button("choice-read", AssetIcon::Mail, "Mark unread", " · Alt+U")
                    }
                    .on_click(toggle(FlagChange::Seen)),
                )
                .child(
                    button(
                        "choice-star",
                        AssetIcon::Star,
                        if starred { "Remove star" } else { "Star" },
                        " · Alt+S",
                    )
                    .selected(starred)
                    .on_click(toggle(FlagChange::Starred)),
                )
                .child(
                    Button::new("choice-leave")
                        .ghost()
                        .icon(IconName::Close)
                        .accessibility_label("Clear the selection")
                        .tooltip("Clear the selection · Esc")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.leave_choice(window, cx);
                        })),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use mailstronaut_core::{
        store::mailbox::{Flags, Membership},
        threads::Groups,
        worker::Worker,
    };

    use super::*;

    const CONTEXT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[tokio::test]
    async fn a_row_is_read_whole_while_an_open_message_is_read_alone() {
        let root = tempfile::tempdir().expect("private profile");
        let owner = Worker::open(root.path().to_owned()).await.expect("worker");
        let store = owner.handle();
        store.ensure_account("a".into()).await.expect("account");
        store
            .bind_mailbox_context("a".into(), CONTEXT.into())
            .await
            .expect("context");
        let folder = store
            .ensure_folder("a".into(), "INBOX".into(), true)
            .await
            .expect("folder")
            .id;
        let uid_validity = NonZeroU32::new(42).expect("validity");
        store
            .select_folder("a".into(), folder, uid_validity)
            .await
            .expect("select");
        let mut ids = Vec::new();
        for uid in 1..=3 {
            let place = Membership {
                folder,
                uid_validity,
                uid: NonZeroU32::new(uid).expect("uid"),
                flags: Flags::default(),
            };
            let mail = format!("Message-ID: <{uid}@example.test>\r\nSubject: S\r\n\r\nText.");
            let cached = store
                .cache_message("a".into(), place, i64::from(uid), None, mail.into_bytes())
                .await;
            ids.push(cached.expect("cache"));
        }
        let snapshot = store
            .conversation_snapshot("a".into())
            .await
            .expect("snapshot")
            .expect("projection needed");
        let groups = vec![ids.clone()];
        store
            .commit_conversations(snapshot, Groups { groups })
            .await
            .expect("project");
        let row = || async {
            let mut rows = store
                .conversation_inbox(vec!["a".into()], None, 10)
                .await
                .expect("rows");
            assert_eq!(rows.len(), 1);
            Row::from(rows.remove(0))
        };
        let read = |row: Row, extent, desired| {
            let store = &store;
            async move {
                mark(
                    store,
                    &row,
                    extent,
                    FlagChange::Seen,
                    desired,
                    CONTEXT.into(),
                )
                .await
                .expect("mark");
            }
        };
        assert_eq!(row().await.unread, 3);
        read(row().await, Extent::Message, true).await;
        assert_eq!(row().await.unread, 2);
        read(row().await, Extent::Conversation, true).await;
        assert_eq!(row().await.unread, 0);
        read(row().await, Extent::Conversation, false).await;
        assert_eq!(
            row().await.unread,
            1,
            "the newest is enough to find it again"
        );
        owner.shutdown().await.expect("shutdown");
    }

    #[test]
    fn a_count_reads_as_a_person_says_it() {
        assert_eq!(super::conversations(1), "1 conversation");
        assert_eq!(super::conversations(12), "12 conversations");
    }
}
