//! What stands where, by the shape of the window.
//!
//! What one opens goes where the window has room to spare: beside the list in a wide window, below
//! it in a tall one, over it where neither fits. In the same way the facts of a message stand
//! beside its letter where that leaves the letter wide enough, and over it otherwise.

use std::ops::Range;

use gpui::component::{
    Disableable as _, IconName, Placement, Sizable as _, TitleBar, WindowExt as _,
    button::{Button, ButtonVariants as _},
    sidebar::COLLAPSED_WIDTH,
};
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Pixels, Size, Styled as _, Window,
    prelude::FluentBuilder as _, px,
};
use mailstronaut_core::store::{browse::Scope, folders::Folder};

use super::{NextConversation, PreviousConversation, View, Workspace};
use crate::mailbox::Shape;

/// The folders with their names.
pub const NAMES: Pixels = px(210.);
/// The least and the most for the column with the facts of a message.
const FACTS: Pixels = px(264.);
const WIDE_FACTS: Pixels = px(360.);
/// A letter gets no wider than this, so that its lines can be read and the eye does not have to
/// travel from the sender to the date.
pub const WIDEST_LETTER: Pixels = px(900.);
/// An answer beside its letter. With less, the buttons over it do not fit.
pub const ANSWER: Range<Pixels> = px(420.)..px(900.);
/// The list above an open message.
pub const LIST_ABOVE: Pixels = px(300.);
/// In a narrower window the folders are a menu.
const RAIL_FROM: Pixels = px(800.);
/// Below this height every line counts more than width does.
const SHORT: Pixels = px(700.);
/// The list stays above an open message from this height on.
const TALL: Pixels = px(900.);
/// Much mail is made 600 px wide, and is not cut off with this.
const LETTER: Pixels = px(620.);
/// Where there is height enough for the facts above it, a letter keeps this.
const WIDE_LETTER: Pixels = px(760.);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Folders {
    Names,
    /// Only their pictures.
    Rail,
    Menu,
}

/// Where an opened message goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Opened {
    Beside,
    Below,
    Over,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    pub folders: Folders,
    pub opened: Opened,
    pub short: bool,
    /// A letter has a column beside it: its facts, or the answer while one is written.
    pub facts: bool,
    /// How wide everything beside the folders is.
    room: Pixels,
    /// How wide an open message is with all that belongs to it.
    reader: Pixels,
}

impl Layout {
    pub fn of(window: &Window) -> Self {
        Self::fitting(window.viewport_size())
    }

    pub(super) fn fitting(window: Size<Pixels>) -> Self {
        let short = window.height < SHORT;
        let list = list_beside(short);
        let reader = if short { FACTS + LETTER } else { LETTER };
        let folders = if window.width >= NAMES + list + reader {
            Folders::Names
        } else if window.width >= RAIL_FROM {
            Folders::Rail
        } else {
            Folders::Menu
        };
        let room = window.width
            - match folders {
                Folders::Names => NAMES,
                Folders::Rail => COLLAPSED_WIDTH,
                Folders::Menu => px(0.),
            };
        let (opened, reader) = if room >= list + reader {
            (Opened::Beside, gpui::size(room - list, window.height))
        } else if window.height >= TALL {
            (Opened::Below, gpui::size(room, window.height - LIST_ABOVE))
        } else {
            (Opened::Over, gpui::size(room, window.height))
        };
        let letter = if reader.height < SHORT {
            LETTER
        } else {
            WIDE_LETTER
        };
        Self {
            folders,
            opened,
            short,
            facts: reader.width >= FACTS + letter,
            room,
            reader: reader.width,
        }
    }

    /// Whether everything stands in the same way in both, if not in the same size.
    pub fn like(self, other: Self) -> bool {
        let arranged = |layout: Self| (layout.folders, layout.opened, layout.short, layout.facts);
        arranged(self) == arranged(other)
    }

    /// How wide the list beside an open message is at first.
    pub const fn list(self) -> Pixels {
        list_beside(self.short)
    }

    /// How wide an answer beside its letter is at first: half of the room, as long as its lines
    /// do not get too long to read.
    pub fn answer(self) -> Pixels {
        (self.reader / 2.).clamp(ANSWER.start, px(620.))
    }

    /// How wide the facts beside a letter are: they have what it leaves.
    pub fn beside(self) -> Pixels {
        (self.reader - WIDEST_LETTER).clamp(FACTS, WIDE_FACTS)
    }

    /// Whether the top of a message has room for the ways to answer, which are below it as well.
    pub fn answers_above(self) -> bool {
        self.reader >= px(516.)
    }

    /// The space around a message. In a narrow window mail needs the width more.
    pub fn margin(self) -> Pixels {
        let beside = if self.facts { self.beside() } else { px(0.) };
        if self.reader - beside >= px(700.) {
            px(20.)
        } else {
            px(8.)
        }
    }

    /// How a row of mail is laid out, with or without a message beside the list.
    pub fn rows(self, beside: bool) -> Shape {
        if !beside && self.room >= px(840.) {
            Shape::Wide
        } else if self.short {
            Shape::Line
        } else {
            Shape::Two
        }
    }

    pub const fn head(self) -> Pixels {
        if self.short { px(44.) } else { px(52.) }
    }

    /// The top of a pane. Side by side they are the title bar: each moves the window, and the
    /// last one has the buttons of the window.
    pub fn bar(self, last: bool) -> TitleBar {
        TitleBar::new()
            .h(self.head())
            .px_2()
            .rounded_none()
            // What is behind all of the pane shows through.
            .bg(gpui::transparent_black())
            .window_controls(last)
    }
}

/// Rows in one line need more width than those in two, and a short window has it.
const fn list_beside(short: bool) -> Pixels {
    if short { px(600.) } else { px(400.) }
}

impl Workspace {
    /// The name of what is shown, on the button that leads elsewhere.
    pub(super) fn place(&self) -> String {
        match self.view {
            View::Compose => "Drafts & outbox".into(),
            View::Reminders => "Reminders".into(),
            View::Settings => "Settings".into(),
            View::Mail => self.mailbox_name(),
        }
    }

    fn mailbox_name(&self) -> String {
        match &self.scope {
            Scope::Inbox | Scope::Kept => "Inbox".into(),
            Scope::Account(id) => self.account_name(id),
            Scope::Junk => "Junk".into(),
            Scope::Folder { account, folder } => {
                let folders = self.folders.iter();
                let folder = folders.clone().find(|other| other.id == *folder);
                let folder = folder.map_or_else(String::new, Folder::label);
                if self.accounts.len() > 1 {
                    // Each account has an inbox, and there is one of all of them.
                    format!("{} · {folder}", self.account_name(account))
                } else {
                    folder
                }
            }
        }
    }

    /// The search says where it looks.
    pub(super) fn name_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.mailbox_name();
        if self.list.read(cx).delegate().place == name {
            return;
        }
        self.search.update(cx, |search, cx| {
            search.set_placeholder(format!("Search {name}"), window, cx);
        });
        self.list
            .update(cx, |list, _| list.delegate_mut().place = name);
    }

    /// Leads to the folders where they or their names do not fit.
    pub(super) fn places_button(&self, named: bool, cx: &Context<Self>) -> AnyElement {
        let unread = self.unread_here();
        Button::new("show-places")
            .ghost()
            .icon(IconName::Menu)
            .when(named, |button| {
                button
                    .label(self.place())
                    .max_w(px(200.))
                    .when(unread > 0, |button| button.child(Self::count(unread, cx)))
            })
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
                    this.sidebar(Folders::Names, window, cx).into_any_element()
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

    /// Whether the open message has the place of the list. An answer needs room as well, and is
    /// worth more than the list above it.
    pub(super) fn covers_list(&self, layout: Layout, cx: &Context<Self>) -> bool {
        let over = match layout.opened {
            Opened::Beside => false,
            Opened::Below => self.answering(cx),
            Opened::Over => self.chosen(cx).len() < 2,
        };
        over && self.open.row.is_some()
    }

    /// The list was asked for, so an open message that covers it makes way.
    pub(super) fn uncover_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.covers_list(Layout::of(window), cx) {
            self.back_to_list(window, cx);
        }
    }

    pub(super) fn back_button(covering: bool, cx: &Context<Self>) -> Button {
        Button::new("back-to-list")
            .ghost()
            .with_size(gpui::component::Size::Medium)
            .icon(if covering {
                IconName::ArrowLeft
            } else {
                IconName::Close
            })
            .accessibility_label("Back to the list")
            .tooltip("Back to the list · Esc")
            .on_click(cx.listener(|this, _, window, cx| this.back_to_list(window, cx)))
    }

    /// Read the conversation listed before or after the open one. With none open, begin where the
    /// arrow keys are.
    pub(super) fn step(&mut self, after: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.view != View::Mail || self.answering(cx) {
            return;
        }
        let rows = self.list.read(cx).delegate();
        let first = || {
            let place = rows.selected.or_else(|| rows.all().first().copied());
            place.and_then(|place| rows.row(place))
        };
        let open = self.open.row.as_ref();
        let row = open.map_or_else(first, |open| rows.beside(open, after));
        let Some(row) = row.cloned() else {
            return;
        };
        self.open(row, window, cx);
    }

    /// Where the list is out of sight, these lead on.
    pub(super) fn step_button(&self, after: bool, cx: &Context<Self>) -> Button {
        let rows = self.list.read(cx).delegate();
        let open = self.open.row.as_ref();
        let (id, icon, name, action) = if after {
            (
                "read-next",
                IconName::ChevronDown,
                "Next conversation",
                &NextConversation as &dyn gpui::Action,
            )
        } else {
            (
                "read-previous",
                IconName::ChevronUp,
                "Previous conversation",
                &PreviousConversation as &dyn gpui::Action,
            )
        };
        Button::new(id)
            .ghost()
            .icon(icon)
            .accessibility_label(name)
            .tooltip(crate::keymap::hint(name, action, cx))
            .disabled(
                self.answering(cx) || open.and_then(|open| rows.beside(open, after)).is_none(),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.step(after, window, cx)))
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

    fn fitting(width: f32, height: f32) -> Layout {
        Layout::fitting(gpui::size(px(width), px(height)))
    }

    #[test]
    fn every_tile_of_a_large_screen_has_its_own_arrangement() {
        let arranged = |width, height| {
            let layout = fitting(width, height);
            (layout.folders, layout.opened, layout.facts)
        };
        let wide = (Folders::Names, Opened::Beside, true);
        assert_eq!(arranged(1904., 1152.), wide);
        assert_eq!(arranged(1904., 572.), wide);
        assert_eq!(arranged(1904., 378.), wide);
        assert_eq!(arranged(948., 1152.), (Folders::Rail, Opened::Below, false));
        assert_eq!(arranged(629., 1152.), (Folders::Menu, Opened::Below, false));
        assert_eq!(arranged(948., 572.), (Folders::Rail, Opened::Over, true));
        assert_eq!(arranged(560., 800.), (Folders::Menu, Opened::Over, false));
    }

    #[test]
    fn rows_take_two_lines_only_where_width_is_what_is_scarce() {
        assert_eq!(fitting(1904., 378.).rows(false), Shape::Wide);
        assert_eq!(fitting(1904., 378.).rows(true), Shape::Line);
        assert_eq!(fitting(1904., 1152.).rows(true), Shape::Two);
        assert_eq!(fitting(629., 1152.).rows(false), Shape::Two);
    }

    #[test]
    fn a_letter_and_its_list_never_get_less_than_they_need() {
        for width in (560..2600).step_by(20) {
            for height in (360..1500).step_by(20) {
                #[expect(clippy::cast_precision_loss, reason = "Both are small.")]
                let layout = fitting(width as f32, height as f32);
                let letter = layout.reader
                    - if layout.facts {
                        layout.beside()
                    } else {
                        px(0.)
                    };
                let inside = letter - layout.margin() * 2.;
                let narrow = width < 620;
                assert!(narrow || inside >= px(600.), "{width}x{height}: {inside:?}");
            }
        }
    }
}
