//! What can be done with all mail of a place, however much there is.

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    Disableable as _, IconName, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
};
use gpui::{Context, IntoElement, ParentElement as _, Styled as _, Window, div};
use mailstronaut_core::worker::Error;

use super::super::{View, Workspace};
use crate::notices::{complain, say};

impl Workspace {
    /// Beside the search: what is done with the list rather than with a message.
    pub(in crate::workspace) fn list_menu(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let workspace = cx.entity().downgrade();
        let (unread, searching) = (self.filter.unread, self.is_searching());
        let menu = move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
            let item =
                |label: &'static str, run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
                    let workspace = workspace.clone();
                    PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        _ = workspace.update(cx, |this, cx| run(this, window, cx));
                    })
                };
            menu.item(item("Unread only", Self::toggle_unread).checked(unread))
                .item(item("Select all", Self::choose_all))
                .separator()
                // A search has no place of its own that could be read.
                .item(item("Mark all as read…", Self::ask_to_read_all).disabled(searching))
        };
        Button::new("list-menu")
            .ghost()
            .icon(AssetIcon::Ellipsis)
            .accessibility_label("List actions")
            .tooltip("List actions")
            .disabled(self.accounts.is_empty() || self.demo)
            .dropdown_menu(menu)
    }

    /// Says that the list has only unread mail, and ends that.
    pub(in crate::workspace) fn unread_only(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        // Escape would forget the search as well.
        let hint = if self.is_searching() {
            "Show read mail too"
        } else {
            "Show read mail too · Esc"
        };
        self.filter.unread.then(|| {
            div().flex_none().child(
                Button::new("leave-unread")
                    .outline()
                    .small()
                    .label("Unread")
                    .icon(IconName::Close)
                    .accessibility_label("Show read mail too")
                    .tooltip(hint)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_unread(window, cx))),
            )
        })
    }

    fn toggle_unread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.unread = !self.filter.unread;
        self.browse = crate::mailbox::Browse::default();
        self.clear_page(window, cx);
        self.refresh(window, cx);
        cx.notify();
    }

    /// Choose every conversation of the list, also those that were not scrolled to yet.
    pub(in crate::workspace) fn choose_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.view != View::Mail {
            return;
        }
        self.browse.all = true;
        self.refresh_rows(window, cx);
        self.list.update(cx, |list, cx| list.focus(window, cx));
    }

    fn ask_to_read_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(handle) = self.handle() else {
            return;
        };
        let (accounts, scope) = (self.accounts.clone(), self.scope.clone());
        let place = self.place();
        let asked = scope.clone();
        let job = self
            .runtime
            .spawn(async move { handle.unread_in(accounts, asked).await });
        cx.spawn_in(window, async move |this, cx| {
            let unread = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if this.scope != scope {
                    return;
                }
                match unread {
                    Ok(Ok(0)) => say(format!("There is no unread mail in {place}."), window, cx),
                    Ok(Ok(unread)) => Self::confirm_reading(unread, &place, window, cx),
                    _ => complain("Unable to count unread mail.", window, cx),
                }
            });
        })
        .detach();
    }

    fn confirm_reading(unread: u32, place: &str, window: &mut Window, cx: &mut Context<Self>) {
        let title = if unread == 1 {
            "Mark 1 message as read?".to_owned()
        } else {
            format!("Mark {} messages as read?", grouped(unread as usize))
        };
        let about = format!(
            "This is all unread mail in {place} that has been downloaded. It is marked as read here and on the server, and that cannot be undone."
        );
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let this = this.clone();
            dialog
                .confirm()
                .title(title.clone())
                .description(about.clone())
                .ok_text("Mark as read")
                .on_ok(move |_, window, cx| {
                    _ = this.update(cx, |this, cx| this.read_all(window, cx));
                    true
                })
        });
    }

    fn read_all(&self, window: &Window, cx: &Context<Self>) {
        let Some(handle) = self.handle() else {
            return;
        };
        let scope = self.scope.clone();
        let accounts: Vec<_> = self
            .accounts
            .iter()
            .filter(|account| scope.account().is_none_or(|only| only == *account))
            .filter_map(|account| Some((account.clone(), self.mail_context(account)?)))
            .collect();
        let job = self.runtime.spawn(async move {
            for (account, context) in accounts {
                handle
                    .mark_all_read(account, scope.clone(), context)
                    .await?;
            }
            Ok::<_, Error>(())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => complain(error.to_string(), window, cx),
                    Err(_) => complain("Unable to mark this mail as read.", window, cx),
                }
                this.after_marks(window, cx);
            });
        })
        .detach();
    }
}

/// A number with commas between its thousands, as it can be long.
pub(in crate::workspace) fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let first = digits.len() % 3;
    let mut text = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && place % 3 == first {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::grouped;

    #[test]
    fn long_numbers_are_read_in_groups_of_three() {
        assert_eq!(
            [7, 999, 1000, 35_912, 1_234_567].map(grouped),
            ["7", "999", "1,000", "35,912", "1,234,567"]
        );
    }
}
