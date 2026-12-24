//! What stands beside what. A window is filled from the right: the open message first, then what
//! is said about it where the window is short, then as many columns of the list as are left.

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    Icon, IconName, Placement, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
};
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Pixels, Size, Styled as _, Window,
    px,
};
use mailstronaut_core::store::{browse::Scope, folders::Folder};

use super::{View, Workspace};
use crate::mailbox::COLUMN;

pub const FOLDERS: Pixels = px(210.);
/// What is said about a message, beside it.
const ABOUT: Pixels = px(300.);
const WIDEST_ABOUT: Pixels = px(420.);
/// Much mail is made 600 px wide, with a margin around it.
const LETTER: Pixels = px(624.);
/// Lines of about a hundred letters. A message has no use for more.
pub const WIDEST_LETTER: Pixels = px(900.);
/// A single column beside a message gives way to it this far.
const NARROWEST_COLUMN: Pixels = px(320.);
/// A list beside a message has no use for wider columns.
const WIDEST_COLUMN: Pixels = px(380.);
/// Below this height, what stands above a message would leave too little of it.
const SHORT: Pixels = px(640.);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Panes {
    /// The folders stand beside the mail rather than in a menu.
    pub folders: bool,
    /// There is little height: rows are low, and heads as well.
    pub short: bool,
    /// Subject, sender, deadline and files stand beside the text of a message, this wide.
    pub about: Option<Pixels>,
    /// Columns of the list beside an open message. With none, the message has the window.
    pub list: u16,
    /// How wide each of them is.
    pub column: Pixels,
}

impl Panes {
    pub fn of(window: &Window) -> Self {
        Self::fit(window.viewport_size())
    }

    fn fit(window: Size<Pixels>) -> Self {
        let folders = window.width >= FOLDERS + COLUMN + LETTER;
        let room = window.width - if folders { FOLDERS } else { px(0.) };
        let short = window.height < SHORT;
        let about = short && room >= ABOUT + LETTER;
        let beside = if about { ABOUT } else { px(0.) };
        let spare = room - beside - WIDEST_LETTER;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "A window holds a handful of columns."
        )]
        let list = if room < beside + LETTER + NARROWEST_COLUMN {
            0
        } else {
            (spare / COLUMN).floor().max(1.) as u16
        };
        let columns = f32::from(list);
        let mut column = (spare / columns.max(1.)).clamp(NARROWEST_COLUMN, WIDEST_COLUMN);
        // The text begins right beside what is about it, so nothing may be left over after it.
        let about = about.then(|| {
            let about = (room - WIDEST_LETTER - column * columns).clamp(ABOUT, WIDEST_ABOUT);
            column = column.max((room - WIDEST_LETTER - about) / columns.max(1.));
            about
        });
        Self {
            folders,
            short,
            about,
            list,
            column,
        }
    }

    /// One thing at a time fits, whatever it is.
    pub const fn single(self) -> bool {
        self.list == 0 && self.about.is_none()
    }

    /// The height of what is on top of a pane.
    pub const fn head(self) -> Pixels {
        if self.short { px(44.) } else { px(52.) }
    }
}

impl Workspace {
    /// The name of what is shown, on the button that leads elsewhere.
    pub(super) fn place(&self) -> String {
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
        panes.list == 0 && self.selected.is_some() && self.chosen(cx).len() < 2
    }

    /// Whether something about messages stands to the right of the list.
    pub(super) const fn beside_list(&self, panes: Panes) -> bool {
        panes.list > 0 && self.selected.is_some()
    }

    /// The list was asked for, so an open message that covers it makes way.
    pub(super) fn uncover_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.covers_list(Panes::of(window), cx) {
            self.back_to_list(window, cx);
        }
    }

    /// Takes the open message out of the window again.
    pub(super) fn back_button(panes: Panes, cx: &Context<Self>) -> Button {
        let (icon, name) = if panes.list == 0 {
            (Icon::new(AssetIcon::ArrowLeft), "Back to the list")
        } else {
            (Icon::new(IconName::Close), "Close the message")
        };
        Button::new("back-to-list")
            .ghost()
            .with_size(gpui::component::Size::Medium)
            .icon(icon)
            .accessibility_label(name)
            .tooltip(format!("{name} · Esc"))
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
    use gpui::size;

    fn fit(width: f32, height: f32) -> Panes {
        Panes::fit(size(px(width), px(height)))
    }

    #[test]
    fn an_open_message_leaves_the_list_what_it_does_not_need() {
        // Left and right halves, quarters, thirds and the whole of a screen of 1920 x 1200.
        for (width, height, folders, about, list) in [
            (1904., 1152., true, false, 2),
            (948., 1152., false, false, 1),
            (1904., 572., true, true, 1),
            (1904., 378., true, true, 1),
            (629., 1152., false, false, 0),
            (948., 572., false, true, 0),
            (629., 378., false, false, 0),
            (3440., 1440., true, false, 6),
        ] {
            let panes = fit(width, height);
            assert_eq!(
                (panes.folders, panes.about.is_some(), panes.list),
                (folders, about, list),
                "{width} x {height}"
            );
        }
    }

    #[test]
    fn everything_fits_at_every_size() {
        for width in (360..4000_u16).step_by(7) {
            for height in [300., 700.] {
                let width = f32::from(width);
                let panes = fit(width, height);
                let letter = px(width)
                    - if panes.folders { FOLDERS } else { px(0.) }
                    - panes.about.unwrap_or(px(0.))
                    - panes.column * f32::from(panes.list);
                assert!(panes.list == 0 || letter >= LETTER, "{width}: {letter}");
                assert!(
                    panes.about.is_none() || letter >= LETTER,
                    "{width}: {letter}"
                );
                // Up to where another column of the list begins.
                assert!(
                    panes.about.is_none() || panes.list == 0 || letter < WIDEST_LETTER + px(1.),
                    "{width}: {letter}"
                );
            }
        }
    }
}
