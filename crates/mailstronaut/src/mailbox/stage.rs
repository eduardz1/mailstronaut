//! The list while its rows are on their way.
//!
//! Kit's list cuts off every row at the edges of its place, and a row on its way is between two of
//! them. So for these few frames everything is drawn as one picture over the list. The list below
//! it has its final shape from the first frame on, and is what takes the pointer and the keys.

use std::time::Instant;

use gpui::component::{ActiveTheme as _, IndexPath, list::ListState};
use gpui::{
    AnyElement, App, Div, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Size, Styled as _, Window, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder as _, px,
};

use super::{Row, Rows, Shape, shape::margin};

/// The edges of a row, inside of which Kit draws what is chosen.
pub(super) const SIDE: Pixels = px(8.);

/// From there to the dot of unread mail, clear of the mark of the chosen row.
pub(super) const EDGE: Pixels = px(10.);

/// What the light adds to the colour of the chosen row: it comes from the left.
pub(super) fn glint(cx: &App) -> Div {
    let accent = cx.theme().ring;
    div()
        .absolute()
        .inset_0()
        .rounded(cx.theme().radius)
        .bg(linear_gradient(
            90.,
            linear_color_stop(accent.opacity(0.08), 0.),
            linear_color_stop(accent.opacity(0.), 0.7),
        ))
        .child(
            div()
                .absolute()
                .left_0()
                .top_1_4()
                .bottom_1_4()
                .w(px(3.))
                .rounded_full()
                .bg(accent),
        )
}

/// Around the row that the keys act on, while the strong mark is on another one that is open.
pub(super) fn ring(cx: &App) -> Div {
    div()
        .absolute()
        .inset_0()
        .rounded(cx.theme().radius)
        .border_1()
        .border_color(cx.theme().ring.opacity(0.6))
}

/// Whether the next frames show things on their way.
pub fn set(list: &mut ListState<Rows>, window: &Window, cx: &App) {
    let several = list.selected_indices(cx).len() > 1;
    let focused = list.focus_handle(cx).is_focused(window);
    let now = Instant::now();
    let offset = list.scroll_handle().offset().y;
    let rows = list.delegate_mut();
    (rows.several, rows.focused) = (several, focused);
    rows.staged = !rows.is_blank() && rows.is_gliding(now);
    rows.follow(offset, now);
    if rows.note_offset(offset) || rows.staged {
        window.request_animation_frame();
    }
}

pub fn stage(list: &ListState<Rows>, window: &Window, cx: &App) -> Option<impl IntoElement> {
    let rows = list.delegate();
    if !rows.staged {
        return None;
    }
    let now = Instant::now();
    let bounds = list.scroll_handle().bounds();
    let offset = list.scroll_handle().offset().y;
    let (height, tall) = (bounds.size.height, rows.shape.row());
    let seen = |top: Pixels| (top > -tall && top < height).then_some(top);
    let shown: Vec<_> = rows
        .near(offset, height, now)
        .filter_map(|index| Some((index, seen(rows.row_now(index, now) + offset)?)))
        .collect();

    let selected = list.selected_indices(cx);
    let selected = if rows.several { selected } else { Vec::new() };
    let open = rows.open.as_ref().and_then(|open| rows.place(open));
    let open = open.filter(|open| !rows.several || selected.contains(open));
    let slot = |top| slot(top, rows, cx);
    let tint = |top: Pixels| {
        let edge = crate::look::gap(cx);
        let behind = cx.theme().list_active;
        slot(top).border_y_1().border_color(edge).bg(behind)
    };
    let light = rows.light_now(now).filter(|_| open.is_some());
    let light = light.and_then(|top| seen(top + offset));
    // Among several chosen rows it goes over their colour.
    let light = light.map(|top| {
        let place = if rows.several { slot(top) } else { tint(top) };
        place.child(glint(cx))
    });
    // Seen from the side of the list, the pointer has not moved.
    let mouse = window.mouse_position();
    let keyed = |index: &IndexPath| rows.focused && rows.selected == Some(*index);
    let pointed = shown.iter().filter(|(index, _)| {
        if keyed(index) {
            return true;
        }
        let top = rows.top(*index) + offset + bounds.top();
        !window.last_input_was_keyboard()
            && bounds.contains(&mouse)
            && mouse.y >= top
            && mouse.y < top + tall
    });
    let pointed = pointed
        .filter(|(index, _)| Some(*index) != open && !selected.contains(index))
        .map(|(index, top)| {
            let apart = keyed(index) && rows.open.is_some();
            let place = slot(*top).bg(cx.theme().list_hover);
            place.when(apart, |place| place.child(ring(cx)))
        });

    // Those that close up take its room, and what leaves is seen in what is left of that.
    let closing = |top: Pixels| {
        let closing = shown
            .iter()
            .filter(|(index, now)| *now > rows.top(*index) + offset + px(0.5) && *now + tall > top);
        closing.map(|(_, now)| *now).reduce(Pixels::min)
    };
    let leaving = rows.leaving(now).map(|(gone, top, progress)| {
        let room = closing(top).map_or(tall, |next| (next - top).clamp(px(0.), tall));
        slot(top)
            .h(room)
            .overflow_hidden()
            .left(SIDE + rows.indent() - px(60.) * progress)
            .right(SIDE + px(60.) * progress)
            .opacity(1. - progress)
            .pl(EDGE)
            .pr_3()
            .flex()
            .id(("leaving", gone.id.cast_unsigned()))
            .child(rows.say(gone, None).arrange(gone, rows.shape, cx))
    });
    let leaving: Vec<_> = leaving.collect();
    let others = shown
        .iter()
        .filter(|(index, _)| selected.contains(index))
        .map(|(_, top)| tint(*top));
    let written = written(rows, &shown, now, cx);
    Some(
        div()
            .id("gliding-rows")
            .absolute()
            .inset_0()
            .overflow_hidden()
            .children(leaving)
            .children(pointed)
            .children(others)
            .children(light)
            .children(headings(rows, offset, now, cx))
            .children(written),
    )
}

/// The place of a row: the same as Kit's, with the line that keeps chosen rows apart.
fn slot(top: Pixels, rows: &Rows, cx: &App) -> Div {
    div()
        .absolute()
        .left(SIDE + rows.indent())
        .right(SIDE)
        .top(top)
        .h(rows.shape.row())
        .rounded(cx.theme().radius)
}

/// What the rows say.
fn written(rows: &Rows, shown: &[(IndexPath, Pixels)], now: Instant, cx: &App) -> Vec<AnyElement> {
    let tall = rows.shape.row();
    let across = rows.across_now(now);
    let next = shown.iter().skip(1).map(|(_, top)| Some(*top));
    let written = shown.iter().zip(next.chain([None]));
    let written = written.filter_map(|((index, top), next)| {
        // Rows with more lines than before are still close together. Each shows as much of
        // itself as there is room for, and never lies on the next.
        let room = next.map(|next| next - *top);
        let room = room.filter(|room| *room > px(0.) && *room < tall);
        let row = rows.row(*index)?;
        let line = slot(*top, rows, cx)
            .when_some(room, |line, room| line.h(room).overflow_hidden())
            .left(SIDE + rows.indent() + across)
            .right(SIDE - across)
            .opacity(rows.presence(row, now))
            .pl(EDGE)
            .pr_3()
            .flex()
            // The words of each row need a name of their own.
            .id(("gliding", row.id.cast_unsigned()))
            .child(
                div()
                    .w_full()
                    .h(tall)
                    .flex()
                    .child(rows.say(row, Some(*index)).arrange(row, rows.shape, cx)),
            );
        Some(line.into_any_element())
    });
    written.collect()
}

/// The headings, each at its row or over it.
fn headings(rows: &Rows, offset: Pixels, now: Instant, cx: &App) -> Vec<AnyElement> {
    let wide = rows.shape == Shape::Wide;
    let heading = |section: usize| {
        let place = div()
            .absolute()
            .id(("gliding-heading", section))
            .left_0()
            .right_0()
            .top(rows.heading_now(section, now)? + offset);
        if !wide {
            return Some(place.children(rows.over(section, cx)).into_any_element());
        }
        let attention = section < rows.mailbox_section();
        let over = rows.shape.heading();
        let place = place.h(over + rows.shape.row()).pt(over);
        let place = place.when(section > 0, |place| place.child(line(cx)));
        let place = place.flex().items_center().pl(SIDE + px(4.));
        let name = margin(rows.heading(section), attention, cx);
        Some(place.child(name).into_any_element())
    };
    (0..rows.sections()).filter_map(heading).collect()
}

/// Parts a section from the one above where headings stand beside the rows, half-way between them.
pub(super) fn line(cx: &App) -> Div {
    div()
        .absolute()
        .top(px(4.))
        .left_3()
        .right_3()
        .h(px(1.))
        .bg(cx.theme().border)
}

/// The rows in sight at a moment. What comes over the list goes over these, and not over the
/// empty room that the list has already left to it.
pub struct Seen {
    rows: Vec<(Row, IndexPath, Pixels)>,
    shape: Shape,
    indent: Pixels,
    size: Size<Pixels>,
}

impl Seen {
    pub fn now(list: &ListState<Rows>) -> Self {
        let (rows, now) = (list.delegate(), Instant::now());
        let size = list.scroll_handle().bounds().size;
        let offset = list.scroll_handle().offset().y;
        let seen = rows.near(offset, size.height, now).filter_map(|index| {
            let top = rows.row_now(index, now) + offset;
            let seen = top > -rows.shape.row() && top < size.height;
            seen.then(|| Some((rows.row(index)?.clone(), index, top)))?
        });
        Self {
            rows: seen.collect(),
            shape: rows.shape,
            indent: rows.indent(),
            size,
        }
    }

    /// The list ended where the window does, so its end is where the end of this place is.
    pub fn draw(&self, rows: &Rows, cx: &App) -> impl IntoElement + use<> {
        let drawn = self.rows.iter().map(|(row, index, top)| {
            let parted = self.indent > px(0.) && index.row == 0 && index.section > 0;
            let line = line(cx).mt(-self.shape.heading());
            div()
                .absolute()
                .id(("seen", row.id.cast_unsigned()))
                .left(SIDE)
                .right(SIDE)
                .top(*top)
                .h(self.shape.row())
                .when(parted, |place| place.child(line))
                .pl(self.indent + EDGE)
                .pr_3()
                .flex()
                .child(rows.say(row, None).arrange(row, self.shape, cx))
        });
        let list = div()
            .id("seen-rows")
            .absolute()
            .right_0()
            .bottom_0()
            .w(self.size.width)
            .h(self.size.height)
            .children(drawn.collect::<Vec<_>>());
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .bg(crate::look::page(cx))
            .child(list)
    }
}
