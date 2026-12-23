//! Parts of a row.

use gpui::base::StyledExt;
use gpui::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    label::Label,
    menu::{PopupMenu, PopupMenuItem},
    tag::Tag,
};
use gpui::{
    App, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    StyledText, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_core::store::folders::FolderRole;
use mailstronaut_mail::imap::FlagChange;
use mailstronaut_search::excerpt::BodyExcerpt;

use super::{Dismiss, Row, RowAction, RowMenuAction};

/// What a row shows only while the pointer is on it.
pub(super) const HOVERED: &str = "mail-row";

/// Kit's text input draws a stray carriage return as a missing glyph, and MIME text
/// is normally CRLF. This changes only the displayed copy, never the cached original.
pub fn display_text(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub(super) fn row_menu(mut menu: PopupMenu, row: &Row, action: &RowMenuAction) -> PopupMenu {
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
pub(super) fn unread_mark(unread: bool, cx: &App) -> impl IntoElement {
    div().flex_none().w_2().when(unread, |view| {
        view.child(div().size_2().rounded_full().bg(cx.theme().blue))
    })
}

pub(super) fn row_sender(
    row: &Row,
    account: Option<String>,
    received: String,
    cx: &App,
) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    // Labels made by one line need names of their own, or a screen reader sees only one of them.
    let small = |id: &'static str, text: String| {
        Label::new(text)
            .id(id)
            .text_xs()
            .text_color(muted)
            .flex_none()
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            Label::new(row.people())
                .flex_1()
                .min_w_0()
                .text_sm()
                .truncate()
                .when(row.unread > 0, StyledExt::font_semibold),
        )
        .when_some(account, |view, account| {
            view.child(small("account", account))
        })
        .child(small("received", received))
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

/// What a row has beside its words, and the button that takes it from the top.
pub(super) fn marks(
    row: &Row,
    dismiss: Option<(Dismiss, i64)>,
    chosen: bool,
    index: usize,
    cx: &App,
) -> impl IntoElement + use<> {
    let name = format!("Dismiss priority for {}", row.subject);
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_2()
        .when_some(dismiss, |view, (dismiss, id)| {
            // Always there for a screen reader, and out of the way of everybody else.
            let button = div().flex_none().when(!chosen, |button| {
                button
                    .opacity(0.)
                    .group_hover(HOVERED, |button| button.opacity(1.))
            });
            view.child(
                button.child(
                    Button::new(("dismiss-priority", index))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Check)
                        .accessibility_label(name)
                        .tooltip("Does not need attention")
                        .on_click(move |_, window, cx| {
                            // The row underneath must not also open, since opening a
                            // message marks it read.
                            cx.stop_propagation();
                            dismiss(id, window, cx);
                        }),
                ),
            )
        })
        .when(row.messages > 1, |view| {
            view.child(
                Tag::secondary()
                    .small()
                    .rounded_full()
                    .child(row.messages.to_string()),
            )
        })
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

pub(super) fn row_subject(
    row: &Row,
    dismiss: Option<(Dismiss, i64)>,
    chosen: bool,
    index: usize,
    cx: &App,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .h(px(22.))
        .child(subject(row).flex_1())
        .child(marks(row, dismiss, chosen, index, cx))
}

/// Amber text is too faint on a light row; what is behind it carries the colour.
pub(super) fn due_tag(due: String, cx: &App) -> Tag {
    Tag::custom(
        crate::look::attention(cx),
        cx.theme().foreground,
        gpui::transparent_black(),
    )
    .small()
    .rounded_full()
    .flex_none()
    .text_size(px(11.))
    .font_medium()
    .child(due)
}

/// How the message begins, or where it has the words searched for.
pub(super) fn snippet(
    row: &Row,
    excerpt: Option<&BodyExcerpt>,
    cx: &App,
) -> impl IntoElement + use<> {
    let style = HighlightStyle {
        color: Some(cx.theme().blue),
        ..Default::default()
    };
    let matches = excerpt.map_or_else(Vec::new, |excerpt| excerpt.highlights(&row.preview));
    div()
        .flex_1()
        .min_w_0()
        .text_size(px(13.))
        .text_color(cx.theme().muted_foreground)
        .truncate()
        .child(
            StyledText::new(row.preview.clone())
                .with_highlights(matches.into_iter().map(|range| (range, style))),
        )
}

pub(super) fn row_preview(
    row: &Row,
    excerpt: Option<&BodyExcerpt>,
    due: Option<String>,
    cx: &App,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .children(due.map(|due| due_tag(due, cx)))
        .child(snippet(row, excerpt, cx))
}
