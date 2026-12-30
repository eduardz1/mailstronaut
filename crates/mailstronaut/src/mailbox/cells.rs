//! Parts of a row.

use gpui::base::StyledExt;
use gpui::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    label::Label,
    list::ListState,
    menu::{PopupMenu, PopupMenuItem},
    tag::Tag,
    tooltip::Tooltip,
};
use gpui::{
    AnyElement, App, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledText, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_core::store::folders::FolderRole;
use mailstronaut_mail::imap::FlagChange;
use mailstronaut_search::excerpt::BodyExcerpt;

use super::{Dismiss, Row, RowAction, Rows};
use crate::countdown::Nearness;

/// What a row shows only while the pointer is on it.
pub(super) const HOVERED: &str = "mail-row";

/// Kit's text input draws a stray carriage return as a missing glyph, and MIME text
/// is normally CRLF. This changes only the displayed copy, never the cached original.
pub fn display_text(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// What can be done with the row that was pressed.
pub fn menu(mut menu: PopupMenu, list: &ListState<Rows>) -> PopupMenu {
    let rows = list.delegate();
    let pressed = list.right_clicked_index().and_then(|place| rows.row(place));
    let Some((row, action)) = pressed.zip(rows.on_row_action.as_ref()) else {
        return menu;
    };
    for (title, choice) in [
        ("Open", RowAction::Open),
        (
            if row.unread == 0 {
                "Mark unread"
            } else {
                "Mark read"
            },
            RowAction::Flag(FlagChange::Seen, row.unread > 0),
        ),
        (
            if row.starred { "Unstar" } else { "Star" },
            RowAction::Flag(FlagChange::Starred, !row.starred),
        ),
        ("Archive", RowAction::Move(FolderRole::Archive)),
        ("Trash", RowAction::Move(FolderRole::Trash)),
        (
            if rows.junk { "Not junk" } else { "Junk" },
            RowAction::Judge,
        ),
        ("Sort mail like this…", RowAction::Sort),
    ] {
        let row = row.clone();
        let action = action.clone();
        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, window, cx| {
            action(&row, choice, window, cx);
        }));
    }
    menu
}

/// A dot beside unread mail, in a column of its own so that every sender lines up.
pub(super) fn unread_mark(shown: f32, cx: &App) -> impl IntoElement + use<> {
    let melted = px(3. * (1. - shown));
    let dot = div().absolute().inset(-melted).rounded_full();
    div()
        .flex_none()
        .relative()
        .size_2()
        .when(shown > 0., |view| {
            view.child(dot.bg(crate::look::unread(cx)).opacity(shown))
        })
}

pub(super) fn sender(row: &Row) -> Label {
    Label::new(row.people())
        .min_w_0()
        .text_sm()
        .truncate()
        .when(row.unread > 0, StyledExt::font_semibold)
}

/// Labels made by one line need names of their own, or a screen reader sees only one of them.
pub(super) fn small(id: &'static str, text: String, cx: &App) -> Label {
    Label::new(text)
        .id(id)
        .flex_none()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
}

/// The account behind its colour.
pub(super) fn account(row: &Row, name: String, cx: &App) -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_1p5()
        .child(crate::hues::dot(&row.account, cx))
        .child(small("account", name, cx).min_w_0().truncate())
}

/// Its colour alone, where the name has no room.
pub(super) fn account_dot(row: &Row, name: String, cx: &App) -> impl IntoElement + use<> {
    div()
        .id(("account-dot", row.id.cast_unsigned()))
        .role(gpui::Role::Image)
        .aria_label(name.clone())
        .p_1()
        .child(crate::hues::dot(&row.account, cx))
        .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
}

pub(super) fn subject(row: &Row) -> Label {
    let subject = if row.subject.trim().is_empty() {
        "(no subject)".to_owned()
    } else {
        row.subject.clone()
    };
    Label::new(subject)
        .min_w_0()
        .text_size(px(13.))
        .truncate()
        .when(row.unread > 0, StyledExt::font_medium)
}

/// Takes a conversation from the top.
pub(super) fn dismiss_button(row: &Row, dismiss: Dismiss, index: usize) -> gpui::Div {
    let id = row.id;
    // Always there for a screen reader, and out of the way of everybody else.
    div()
        .flex_none()
        .opacity(0.)
        .group_hover(HOVERED, |button| button.opacity(1.))
        .child(
            Button::new(("dismiss-priority", index))
                .ghost()
                .xsmall()
                .icon(IconName::Check)
                .accessibility_label(format!("Dismiss priority for {}", row.subject))
                .tooltip("Does not need attention")
                .on_click(move |_, window, cx| {
                    // The row underneath must not also open, since opening a
                    // message marks it read.
                    cx.stop_propagation();
                    dismiss(id, window, cx);
                }),
        )
}

/// How many messages there are, and whether they have files or a star.
pub(super) fn marks(row: &Row, count: AnyElement, cx: &App) -> impl IntoElement + use<> {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .when(row.messages > 1, |view| view.child(count))
        .when(row.files, |view| {
            view.child(
                Icon::new(gpui::assets::IconName::Paperclip)
                    .xsmall()
                    .text_color(cx.theme().muted_foreground),
            )
        })
        .when(row.starred, |view| {
            view.child(
                Icon::new(IconName::StarFill)
                    .xsmall()
                    .text_color(cx.theme().warning),
            )
        })
}

/// When something has to be done.
pub(super) struct Due {
    pub(super) words: String,
    /// For a row with little room.
    pub(super) brief: String,
    pub(super) near: Option<Nearness>,
}

/// Amber text is too faint on a light row; what is behind it carries the colour.
pub fn due_tag(words: String, near: Option<Nearness>, cx: &App) -> Tag {
    let behind = near.map_or_else(|| crate::look::attention(cx), |near| near.behind(cx));
    Tag::custom(behind, cx.theme().foreground, gpui::transparent_black())
        .small()
        .rounded_full()
        .flex_none()
        .text_size(px(11.))
        .font_medium()
        .gap_1()
        .children(near.map(|near| near.ring(px(10.), cx)))
        .child(words)
}

/// How the message begins, or where it has the words searched for.
pub(super) fn snippet(row: &Row, excerpt: Option<&BodyExcerpt>, cx: &App) -> gpui::Div {
    let style = HighlightStyle {
        color: Some(cx.theme().blue),
        ..Default::default()
    };
    let matches = excerpt.map_or_else(Vec::new, |excerpt| excerpt.highlights(&row.preview));
    let text = StyledText::new(row.preview.clone())
        .with_highlights(matches.into_iter().map(|range| (range, style)));
    // GPUI shapes all of a long text to learn how wide it would like to be, or before `truncate`
    // cuts it. In a place of a known size, and cut as one line, only what is seen is shaped.
    div().flex_1().h_full().relative().child(
        div()
            .absolute()
            .inset_0()
            .text_size(px(13.))
            .text_color(cx.theme().muted_foreground)
            .line_clamp(1)
            .text_ellipsis()
            .child(text),
    )
}
