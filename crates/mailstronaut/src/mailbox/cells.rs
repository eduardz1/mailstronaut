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
    App, HighlightStyle, IntoElement, ParentElement as _, Styled as _, StyledText, div,
    prelude::FluentBuilder as _,
};
use mailstronaut_core::store::folders::FolderRole;
use mailstronaut_mail::imap::FlagChange;
use mailstronaut_search::excerpt::BodyExcerpt;

use super::{Dismiss, Row, RowAction, RowMenuAction};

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

pub(super) fn row_subject(
    row: &Row,
    dismiss: Option<(Dismiss, i64)>,
    index: usize,
    cx: &App,
) -> impl IntoElement {
    let subject = if row.subject.trim().is_empty() {
        "(no subject)".to_owned()
    } else {
        row.subject.clone()
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .h_6()
        .child(
            Label::new(subject)
                .flex_1()
                .min_w_0()
                .text_sm()
                .truncate()
                .when(row.unread > 0, StyledExt::font_medium),
        )
        .when(row.messages > 1, |view| {
            view.child(Tag::secondary().small().child(row.messages.to_string()))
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
        .when_some(dismiss, |view, (dismiss, id)| {
            view.child(
                Button::new(("dismiss-priority", index))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Close)
                    .accessibility_label(format!("Dismiss priority for {}", row.subject))
                    .tooltip("Does not need attention")
                    .on_click(move |_, window, cx| {
                        // The row underneath must not also open, since opening a
                        // message marks it read.
                        cx.stop_propagation();
                        dismiss(id, window, cx);
                    }),
            )
        })
}

pub(super) fn row_preview(
    row: &Row,
    excerpt: Option<&BodyExcerpt>,
    due: Option<String>,
    cx: &App,
) -> impl IntoElement {
    let style = HighlightStyle {
        color: Some(cx.theme().blue),
        ..Default::default()
    };
    let matches = excerpt.map_or_else(Vec::new, |excerpt| excerpt.highlights(&row.preview));
    div()
        .flex()
        .items_center()
        .gap_2()
        .when_some(due, |view, due| {
            // Amber text is too faint on a light row; the border carries the color.
            view.child(
                Tag::warning()
                    .outline()
                    .small()
                    .flex_none()
                    .text_color(cx.theme().foreground)
                    .child(due),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .truncate()
                .child(
                    StyledText::new(row.preview.clone())
                        .with_highlights(matches.into_iter().map(|range| (range, style))),
                ),
        )
}
