//! What fits beside what. The list and the open message take turns, and in a narrow window the
//! folders fold into a menu.

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    Disableable as _, IconName, Placement, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
};
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Pixels, Styled as _, Window, px,
};
use mailstronaut_core::store::{browse::Scope, folders::Folder};

use super::{View, Workspace};

/// The folders beside a row in one line need at least this.
const TWO: Pixels = px(820.);
/// The names of the folders beside such rows need at least this.
const NAMES: Pixels = px(1200.);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Panes {
    /// The folders, and beside them the list or the open message.
    Two,
    One,
}

/// The folders at the side of the window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FolderBar {
    /// Only their pictures, with their names in tooltips.
    Rail,
    Names,
}

impl FolderBar {
    /// What to show as long as nobody chose.
    pub fn fitting(window: &Window) -> Self {
        if window.viewport_size().width >= NAMES {
            Self::Names
        } else {
            Self::Rail
        }
    }
}

impl Panes {
    pub fn of(window: &Window) -> Self {
        Self::in_width(window.viewport_size().width)
    }

    fn in_width(width: Pixels) -> Self {
        if width >= TWO { Self::Two } else { Self::One }
    }
}

impl Workspace {
    /// The name of what is shown, on the button that leads elsewhere.
    fn place(&self) -> String {
        match (&self.view, &self.scope) {
            (View::Compose, _) => "Drafts & outbox".into(),
            (View::Reminders, _) => "Reminders".into(),
            (View::Settings, _) => "Settings".into(),
            (View::Mail, Scope::Inbox | Scope::Kept) => "Inbox".into(),
            (View::Mail, Scope::Account(id)) => self
                .declaration
                .active()
                .and_then(|config| config.account(id))
                .map_or_else(|| id.clone(), |account| self.account_label(account)),
            (View::Mail, Scope::Folder { folder, .. }) => self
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
                .update(cx, |this, cx| {
                    this.sidebar(FolderBar::Names, window, cx)
                        .into_any_element()
                })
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
    pub(super) fn covers_list(&self, cx: &Context<Self>) -> bool {
        self.selected.is_some() && self.chosen(cx).len() < 2
    }

    /// The list was asked for, so an open message that covers it makes way.
    pub(super) fn uncover_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.covers_list(cx) {
            self.back_to_list(window, cx);
        }
    }

    /// Read the conversation listed before or after the open one.
    fn step(&mut self, after: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.list.read(cx).delegate();
        let Some(row) = self
            .selected
            .as_ref()
            .and_then(|open| rows.beside(open, after))
            .cloned()
        else {
            return;
        };
        let place = rows.place(&row);
        self.list
            .update(cx, |list, cx| list.set_selected_index(place, window, cx));
        self.open(row, window, cx);
    }

    pub(super) fn step_button(&self, after: bool, cx: &Context<Self>) -> Button {
        let rows = self.list.read(cx).delegate();
        let there = self
            .selected
            .as_ref()
            .is_some_and(|open| rows.beside(open, after).is_some());
        let (id, icon, name) = if after {
            ("read-next", IconName::ChevronDown, "Next conversation")
        } else {
            (
                "read-previous",
                IconName::ChevronUp,
                "Previous conversation",
            )
        };
        Button::new(id)
            .ghost()
            .with_size(gpui::component::Size::Medium)
            .icon(icon)
            .accessibility_label(name)
            .tooltip(name)
            .disabled(!there)
            .on_click(cx.listener(move |this, _, window, cx| this.step(after, window, cx)))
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
    fn folders_fold_in_a_narrow_window() {
        assert_eq!(Panes::in_width(px(960.)), Panes::Two);
        assert_eq!(Panes::in_width(px(640.)), Panes::One);
    }
}
