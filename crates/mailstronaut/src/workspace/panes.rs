//! What fits beside what. Folders fold into a menu first; then the list and the open message
//! take turns.

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    IconName, Placement, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
};
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Pixels, Styled as _, Window, px,
};
use mailstronaut_core::store::{browse::Scope, mailbox::Folder};

use super::{View, Workspace};

/// Folders, list and message side by side need at least this.
const THREE: Pixels = px(1060.);
/// The list and a message with its whole toolbar side by side need at least this.
const TWO: Pixels = px(820.);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Panes {
    Three,
    Two,
    One,
}

impl Panes {
    pub fn of(window: &Window) -> Self {
        Self::in_width(window.viewport_size().width)
    }

    fn in_width(width: Pixels) -> Self {
        if width >= THREE {
            Self::Three
        } else if width >= TWO {
            Self::Two
        } else {
            Self::One
        }
    }
}

impl Workspace {
    /// The name of what is shown, on the button that leads elsewhere.
    fn place(&self) -> String {
        match (&self.view, &self.scope) {
            (View::Compose, _) => "Drafts & outbox".into(),
            (View::Reminders, _) => "Reminders".into(),
            (View::Accounts, _) => "Settings".into(),
            (View::Inbox, Scope::Inbox | Scope::Kept) => "Inbox".into(),
            (View::Inbox, Scope::Account(id)) => self
                .declaration
                .active()
                .and_then(|config| config.accounts.iter().find(|account| &account.id == id))
                .map_or_else(|| id.clone(), |account| self.account_label(account)),
            (View::Inbox, Scope::Folder { folder, .. }) => self
                .folders
                .iter()
                .find(|other| other.id == *folder)
                .map_or_else(String::new, Folder::label),
        }
    }

    /// Stands in for the folders where they do not fit.
    pub(super) fn places_button(&self, cx: &Context<Self>) -> AnyElement {
        Button::new("show-places")
            .ghost()
            .icon(IconName::Menu)
            .label(self.place())
            .max_w(px(170.))
            .accessibility_label(format!("{}. Show mailboxes", self.place()))
            .tooltip("Show mailboxes")
            .on_click(cx.listener(|_, _, window, cx| Self::show_places(window, cx)))
            .into_any_element()
    }

    fn show_places(window: &mut Window, cx: &mut Context<Self>) {
        let workspace = cx.entity().downgrade();
        window.open_sheet_at(Placement::Left, cx, move |sheet, window, cx| {
            let places = workspace
                .update(cx, |this, cx| this.sidebar(window, cx).into_any_element())
                .ok();
            sheet
                .title("Mailboxes")
                .size(px(270.))
                .resizable(false)
                .p_0()
                .children(places)
        });
    }

    /// Choosing a place ends the choice.
    pub(super) fn hide_places(window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_sheet(cx) {
            window.close_sheet(cx);
        }
    }

    /// Whether the list gives its place to the open message.
    pub(super) fn covers_list(&self, panes: Panes, cx: &Context<Self>) -> bool {
        panes == Panes::One && self.selected.is_some() && self.chosen(cx).len() < 2
    }

    /// The list was asked for, so an open message that covers it makes way.
    pub(super) fn uncover_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.covers_list(Panes::of(window), cx) {
            self.back_to_list(window, cx);
        }
    }

    pub(super) fn back_button(cx: &Context<Self>) -> Button {
        Button::new("back-to-list")
            .ghost()
            .with_size(gpui::component::Size::Medium)
            .icon(AssetIcon::ArrowLeft)
            .accessibility_label("Back to the list")
            .tooltip("Back to the list · Esc")
            .on_click(cx.listener(|this, _, window, cx| this.back_to_list(window, cx)))
    }

    pub(super) fn back_to_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.replying.is_some() {
            self.leave_reply(window, cx);
        }
        self.retire_open(window, cx);
        self.list.update(cx, |list, cx| list.focus(window, cx));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_fold_before_the_list_and_message_take_turns() {
        assert_eq!(Panes::in_width(px(1280.)), Panes::Three);
        assert_eq!(Panes::in_width(px(960.)), Panes::Two);
        assert_eq!(Panes::in_width(px(640.)), Panes::One);
    }
}
