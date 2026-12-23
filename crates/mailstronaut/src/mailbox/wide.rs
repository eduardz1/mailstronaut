//! A row across the whole window: one line, with its parts in columns.

use gpui::component::{ActiveTheme as _, Sizable as _, label::Label};
use gpui::{
    App, IntoElement, ParentElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
    relative,
};
use mailstronaut_search::excerpt::BodyExcerpt;

use super::{
    Dismiss, Row,
    cells::{due_tag, marks, snippet, subject},
};
use crate::faces::{self, Faces};

/// What is known of a row beside the row itself.
pub(super) struct Beside<'a> {
    pub(super) faces: Option<&'a Faces>,
    pub(super) excerpt: Option<&'a BodyExcerpt>,
    pub(super) account: Option<String>,
    pub(super) received: String,
    pub(super) due: Option<String>,
    pub(super) dismiss: Option<(Dismiss, i64)>,
    pub(super) chosen: bool,
    pub(super) index: usize,
}

pub(super) fn line(row: &Row, beside: Beside<'_>, cx: &App) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    // Labels made by one line need names of their own, or a screen reader sees only one of them.
    let column = |id: &'static str, text: String, width: f32| {
        Label::new(text)
            .id(id)
            .w(px(width))
            .flex_none()
            .truncate()
            .text_xs()
            .text_color(muted)
    };
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap_3()
        .child(faces::avatar(beside.faces, row.face(), row.address.as_deref()).with_size(px(28.)))
        .child(
            Label::new(row.people())
                .w(px(190.))
                .flex_none()
                .truncate()
                .text_sm()
                .when(row.unread > 0, gpui::base::StyledExt::font_semibold),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    subject(row)
                        .flex_none()
                        .max_w(relative(0.6))
                        .when(row.unread > 0, gpui::base::StyledExt::font_semibold),
                )
                .child(snippet(row, beside.excerpt, cx)),
        )
        .children(beside.due.map(|due| due_tag(due, cx)))
        .child(marks(row, beside.dismiss, beside.chosen, beside.index, cx))
        .children(
            beside
                .account
                .map(|account| column("account", account, 90.)),
        )
        .child(column("received", beside.received, 64.).text_right())
}
