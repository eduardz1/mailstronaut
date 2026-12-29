//! How much of a row goes into one line, which the room for the list decides.

use gpui::base::StyledExt as _;
use gpui::component::{ActiveTheme as _, Sizable as _, label::Label, list::ListState, tag::Tag};
use gpui::{
    AnyElement, App, BoxShadow, Context, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, ScrollStrategy, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, relative,
};
use mailstronaut_search::excerpt::BodyExcerpt;

use super::{
    Dismiss, Row, Rows,
    cells::{
        Due, HOVERED, account, account_dot, dismiss_button, due_tag, marks, sender, small, snippet,
        subject, unread_mark,
    },
};
use crate::{
    faces::{self, Faces},
    workspace::Opened,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Shape {
    /// One line, with the headings beside the rows rather than over them.
    Wide,
    /// One line without the beginning of the text.
    Line,
    /// Two lines.
    #[default]
    Two,
}

impl Shape {
    pub(super) const fn row(self) -> Pixels {
        match self {
            Self::Wide => px(38.),
            Self::Line => px(34.),
            Self::Two => px(58.),
        }
    }

    pub(super) const fn heading(self) -> Pixels {
        match self {
            // The headings are beside the rows. This is the room for a line between two sections.
            Self::Wide => px(9.),
            Self::Line => px(28.),
            Self::Two => px(32.),
        }
    }

    /// How far the headings push the rows aside.
    pub(super) const fn indent(self) -> Pixels {
        match self {
            Self::Wide => px(132.),
            Self::Line | Self::Two => px(0.),
        }
    }
}

/// What is shown of a row beside what it says itself.
pub(super) struct Beside<'a> {
    pub(super) faces: Option<&'a Faces>,
    pub(super) excerpt: Option<&'a BodyExcerpt>,
    pub(super) account: Option<String>,
    pub(super) received: String,
    pub(super) due: Option<Due>,
    pub(super) dismiss: Option<Dismiss>,
    pub(super) index: usize,
    /// How much of the dot beside unread mail can be seen.
    pub(super) dot: f32,
}

impl Beside<'_> {
    pub(super) fn arrange(self, row: &Row, shape: Shape, cx: &App) -> AnyElement {
        match shape {
            Shape::Two => self.two(row, cx),
            Shape::Wide | Shape::Line => self.line(row, shape == Shape::Wide, cx),
        }
    }

    fn face(&self, row: &Row, size: f32, cx: &App) -> impl gpui::IntoElement + use<> {
        // A gap in the colour of the list keeps it apart from what is behind a chosen row.
        let gap = BoxShadow::new(px(0.), px(0.), crate::look::gap(cx)).spread_radius(px(2.));
        div()
            .flex_none()
            .rounded_full()
            .shadow(vec![gap])
            .child(faces::avatar(
                self.faces,
                row.face(),
                row.address.as_deref(),
                px(size),
                cx,
            ))
    }

    /// Everything in columns, so that the eye can run down one of them.
    fn line(self, row: &Row, wide: bool, cx: &App) -> AnyElement {
        let face = self.face(row, 24., cx);
        let index = self.index;
        let count = small("messages", row.messages.to_string(), cx).into_any_element();
        // Beside an open message the subject needs all the room there is.
        let (least, written) = if wide {
            (px(124.), words(row, self.excerpt, cx))
        } else {
            (px(104.), subject(row).flex_1().into_any_element())
        };
        let due = self.due.map(|due| {
            let words = if wide { due.words } else { due.brief };
            due_tag(words, due.near, cx)
        });
        let received = small("received", self.received, cx).text_right();
        let received = match self.dismiss {
            // Under the pointer the button takes the place of the date.
            Some(dismiss) => div()
                .relative()
                .child(
                    div()
                        .group_hover(HOVERED, |date| date.opacity(0.))
                        .child(received),
                )
                .child(
                    dismiss_button(row, dismiss, index)
                        .absolute()
                        .top(px(-2.))
                        .right(px(-4.)),
                ),
            None => div().child(received),
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .map(|line| if wide { line.gap_2p5() } else { line.gap_2() })
            .child(unread_mark(self.dot, cx))
            .child(face)
            .child(
                sender(row)
                    .flex_none()
                    .w(relative(0.16))
                    .min_w(least)
                    .max_w(px(200.)),
            )
            .child(written)
            .child(marks(row, count, cx))
            .children(due)
            .children(self.account.map(|name| {
                if wide {
                    account(row, name, cx).w(px(64.)).into_any_element()
                } else {
                    account_dot(row, name, cx).into_any_element()
                }
            }))
            .child(received.flex_none().w(px(68.)).whitespace_nowrap())
            .into_any_element()
    }

    /// Who, when and until when; and below it, what about.
    fn two(self, row: &Row, cx: &App) -> AnyElement {
        let line = || div().flex().items_center().gap_2();
        let face = self.face(row, 34., cx);
        let index = self.index;
        let count = Tag::secondary()
            .small()
            .rounded_full()
            .child(row.messages.to_string())
            .into_any_element();
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .child(unread_mark(self.dot, cx))
            .child(face)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        line()
                            .h(px(22.))
                            .child(sender(row).flex_1())
                            .children(self.due.map(|due| due_tag(due.words, due.near, cx)))
                            .children(self.account.map(|name| account(row, name, cx)))
                            .child(small("received", self.received, cx)),
                    )
                    .child(
                        line()
                            .h(px(20.))
                            .child(words(row, self.excerpt, cx))
                            .children(
                                self.dismiss
                                    .map(|dismiss| dismiss_button(row, dismiss, index)),
                            )
                            .child(marks(row, count, cx)),
                    ),
            )
            .into_any_element()
    }
}

/// The subject, and the beginning of the text where enough of it fits beside that: the next
/// line is out of sight.
fn words(row: &Row, excerpt: Option<&BodyExcerpt>, cx: &App) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .h(px(20.))
        .flex()
        .flex_wrap()
        .gap_x_2()
        .overflow_hidden()
        .child(subject(row).flex_none().max_w_full())
        .child(snippet(row, excerpt, cx).min_w(px(80.)))
        .into_any_element()
}

/// The heading of a section, in a column beside its rows.
pub(super) fn margin(heading: Option<String>, attention: bool, cx: &App) -> gpui::Div {
    div()
        // With the gap before the rows.
        .w(Shape::Wide.indent() - px(8.))
        .flex_none()
        .pl_3()
        .children(heading.map(|heading| {
            Label::new(heading)
                .text_xs()
                .font_semibold()
                .truncate()
                .when(!attention, |title| {
                    title.text_color(cx.theme().muted_foreground)
                })
        }))
}

/// Lay out the rows for the room that an open message leaves them. A list that was scrolled for
/// such a message goes back. Otherwise the open row, or else the first one in sight, stays where
/// it is, and a list that shows its beginning goes on showing it.
pub fn reshape(
    list: &mut ListState<Rows>,
    shape: Shape,
    opened: Option<Opened>,
    open: Option<&Row>,
    window: &mut Window,
    cx: &mut Context<ListState<Rows>>,
) {
    if list.delegate().shape == shape && list.delegate().opened == opened {
        return;
    }
    let rows = list.delegate();
    let lead = list.selected_index().and_then(|place| rows.row(place));
    let open = open.or(lead);
    let mut offset = list.scroll_handle().offset();
    let height = list.scroll_handle().bounds().size.height;
    let now = std::time::Instant::now();
    // The window can just have become much taller, and then more rows are seen on their way.
    let reach = height.max(window.viewport_size().height);
    let before = rows.before(offset.y, reach, now).all();
    let seen = open.and_then(|open| {
        let (row, y) = rows.positions().find(|(row, _)| row.same_group(open))?;
        let top = y + offset.y;
        (top >= px(0.) && top < height).then(|| (row.clone(), -top))
    });
    let place = open
        .filter(|_| seen.is_some())
        .and_then(|open| rows.place(open));
    let kept = if offset.y < px(0.) {
        seen.or_else(|| rows.anchor(offset.y))
    } else {
        None
    };
    let rows = list.delegate_mut();
    let away = rows.is_away(offset.y);
    rows.leave_home(offset.y);
    rows.shape = shape;
    rows.opened = opened;
    let home = if away { rows.way_home(offset.y) } else { None };
    let kept = || rows.anchored_offset(kept?, &[].into());
    if let Some(y) = home.or_else(kept) {
        offset.y = y.min(px(0.));
        list.scroll_handle().set_offset(offset);
    }
    if let Some(place) = place {
        list.scroll_to_item(place, ScrollStrategy::Nearest, window, cx);
    }
    if !cx.reduce_motion() {
        list.delegate_mut().go_from(before, offset.y, reach, now);
        list.delegate_mut().follow_all();
    }
    cx.notify();
}
