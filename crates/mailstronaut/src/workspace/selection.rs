//! Acting on conversations of the list: one, or several chosen together.

mod moving;

use gpui::assets::IconName as AssetIcon;
use gpui::base::StyledExt as _;
use gpui::component::{
    ActiveTheme as _, IconName, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    label::Label,
    toolbar::Toolbar,
};
use gpui::{
    AnyElement, App, Context, Focusable as _, IntoElement as _, ParentElement as _, Styled as _,
    Window, div, px,
};
use mailstronaut_core::{
    store::{self, folders::FolderRole},
    worker::{Error, Handle},
};
use mailstronaut_mail::imap::FlagChange;

use super::{View, Workspace};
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
        if self.view != View::Mail || self.composer.read(cx).is_focused(window, cx) {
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
        let account = config.account(account)?;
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

    /// What can be done with several chosen rows: archive, trash, read and star, in this order.
    fn choice_buttons(rows: &[Row], written: bool, cx: &Context<Self>) -> [AnyElement; 4] {
        let button = |id: &'static str, icon: AssetIcon, name: &'static str, keys: &str| {
            let button = Button::new(id).icon(icon).tooltip(format!("{name}{keys}"));
            if written {
                button.outline().label(name)
            } else {
                button.ghost().accessibility_label(name)
            }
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
        let (read, read_icon) = if rows.iter().any(|row| row.unread > 0) {
            ("Mark read", AssetIcon::MailOpen)
        } else {
            ("Mark unread", AssetIcon::Mail)
        };
        let starred = rows.iter().all(|row| row.starred);
        let star = if starred { "Remove star" } else { "Star" };
        [
            button("choice-archive", AssetIcon::Archive, "Archive", " · Alt+E")
                .on_click(relocate(FolderRole::Archive))
                .into_any_element(),
            button(
                "choice-trash",
                AssetIcon::Trash,
                "Move to Trash",
                " · Delete",
            )
            .on_click(relocate(FolderRole::Trash))
            .into_any_element(),
            button("choice-read", read_icon, read, " · Alt+U")
                .on_click(toggle(FlagChange::Seen))
                .into_any_element(),
            button("choice-star", AssetIcon::Star, star, " · Alt+S")
                .selected(starred)
                .on_click(toggle(FlagChange::Starred))
                .into_any_element(),
        ]
    }

    /// Where the message would be, with everything written out.
    pub(super) fn choice_commands(&self, cx: &Context<Self>) -> AnyElement {
        let row = || div().flex().items_center().justify_center().gap_2();
        let [archive, trash, read, star] = Self::choice_buttons(&self.chosen(cx), true, cx);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(row().child(archive).child(trash))
            .child(
                row()
                    .child(read)
                    .child(star)
                    .child(div().flex_none().child(self.move_picker_control(true))),
            )
            .child(
                row().child(
                    Button::new("choice-leave")
                        .ghost()
                        .label("Clear the selection")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.leave_choice(window, cx);
                        })),
                ),
            )
            .into_any_element()
    }

    /// How many conversations are chosen, and what can be done with them.
    pub(super) fn choice_tools(&self, cx: &Context<Self>) -> Option<Toolbar> {
        let rows = self.chosen(cx);
        if rows.len() < 2 {
            return None;
        }
        let [archive, trash, read, star] = Self::choice_buttons(&rows, false, cx);
        Some(
            Toolbar::new("choice-actions")
                .with_size(gpui::component::Size::Medium)
                .content(
                    div().flex_1().min_w_0().pr_2().child(
                        Label::new(format!("{} selected", rows.len()))
                            .text_sm()
                            .font_semibold()
                            .truncate(),
                    ),
                )
                .content(archive)
                .content(trash)
                // Its trigger would take all the free width by itself.
                .content(div().flex_none().child(self.move_picker_control(false)))
                .content(read)
                .content(star)
                .child(
                    Button::new("choice-leave")
                        .ghost()
                        .icon(IconName::Close)
                        .accessibility_label("Clear the selection")
                        .tooltip("Clear the selection · Esc")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.leave_choice(window, cx);
                        })),
                ),
        )
    }

    /// Below the list, where there is no room beside the search.
    pub(super) fn choice_bar(&self, cx: &Context<Self>) -> Option<Toolbar> {
        Some(
            self.choice_tools(cx)?
                .flex_none()
                .w_full()
                .h(px(48.))
                .pl_4()
                .pr_2()
                .border_t_1()
                .border_color(cx.theme().border),
        )
    }
}

#[cfg(test)]
mod tests;
