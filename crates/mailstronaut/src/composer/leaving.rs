//! A message that was sent folds down into the notice which says so. The words go with it and
//! fade, so one sees that it is this letter which is done, and where the notice came from.

use std::{cell::Cell, rc::Rc, time::Instant};

use gpui::component::{ActiveTheme as _, Colorize as _, ElementExt as _, Icon, IconName};
use gpui::{
    AnyElement, App, Bounds, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, SharedString, Styled as _, Window, anchored, deferred, div, phi, point, px, rems, size,
};
use mailstronaut_core::store::drafts::Draft;

use super::{Activity, Composer, Event};
use crate::motion::{FOLD, between, folding, part};

#[derive(Default)]
pub(super) struct Sheet {
    /// Where it was drawn last, and whether the fields were beside it.
    place: Rc<Cell<(Bounds<Pixels>, bool)>>,
    /// When it set out, and what the notice says.
    pub(super) left: Option<(Instant, SharedString)>,
}

/// Where Kit puts a notice of one line.
fn notice_place(window: &Window, cx: &App) -> Bounds<Pixels> {
    let settings = &cx.theme().notification;
    let whole = window.viewport_size();
    let sides = settings.margins.left + settings.margins.right;
    let width = settings.width.min(whole.width - sides);
    let line = phi().to_pixels(rems(0.875).into(), window.rem_size());
    let height = rems(1.75).to_pixels(window.rem_size()) + line + px(2.);
    let top = whole.height - settings.margins.bottom - height;
    Bounds::new(point((whole.width - width) / 2., top), size(width, height))
}

impl Composer {
    /// The sheet in its place, which is all of what is written on it.
    pub(super) fn sheet(&self, draft: &Draft, beside: bool, cx: &Context<Self>) -> AnyElement {
        let place = self.sheet.place.clone();
        div()
            .size_full()
            .on_prepaint(move |bounds, _, _| place.set((bounds, beside)))
            .child(self.letter(draft, beside, cx))
            .into_any_element()
    }

    /// Close the editor on a message that was sent. It is empty once the words are out of sight,
    /// or as soon as another message is started.
    pub(super) fn leave(
        &mut self,
        said: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.expected = None;
        if cx.reduce_motion() || self.sheet.place.get().0.size.height <= px(0.) {
            self.close_editor(window, cx);
            return;
        }
        self.activity = Activity::Leaving;
        self.sheet.left = Some((Instant::now(), said));
        let generation = self.generation;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(FOLD).await;
            _ = this.update_in(cx, |this, window, cx| {
                if generation == this.generation {
                    let left = this.sheet.left.take();
                    this.activity = Activity::Idle;
                    this.close_editor(window, cx);
                    this.sheet.left = left;
                    cx.emit(Event::Changed);
                }
            });
        })
        .detach();
    }

    pub const fn has_left(&self) -> bool {
        self.sheet.left.is_some()
    }

    /// The sheet on its way, to be drawn over the whole window. It lies on the notice for a few
    /// frames more, so that there is none with neither.
    pub fn leaving(&self, window: &Window, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let (since, said) = self.sheet.left.as_ref()?;
        let gone = since.elapsed().as_secs_f32() / FOLD.as_secs_f32();
        if gone >= 1.25 {
            return None;
        }
        let gone = gone.min(1.);
        let (from, beside) = self.sheet.place.get();
        let to = notice_place(window, cx);
        let at = between(from, to, folding(gone));
        let theme = cx.theme();
        let mut edge = crate::look::edge(cx);
        let above = part(gone, 0., 0.2) * (1. - part(gone, 0.7, 1.));
        edge.color = edge.color.opacity(above);
        // It has the colour of the list that it crosses.
        let outline = theme.ring.mix_oklab(theme.border, 0.5 * above);
        let words = 1. - part(gone, 0.1, 0.55);
        let words = self.draft.as_ref().filter(|_| words > 0.).map(|draft| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(from.size.width)
                .h(from.size.height)
                .opacity(words)
                .child(self.letter(draft, beside, cx))
        });
        let notice = div()
            .absolute()
            .bottom_0()
            .left_0()
            .w(at.size.width)
            .px_4()
            .py_3p5()
            .flex()
            .gap_3()
            .text_sm()
            .opacity(part(gone, 0.5, 0.9))
            .child(
                div()
                    .flex_none()
                    .h(rems(1.25))
                    .flex()
                    .items_center()
                    .child(Icon::new(IconName::CircleCheck).text_color(theme.success)),
            )
            .child(div().flex_1().min_w_0().truncate().child(said.clone()));
        let card = div()
            // Nothing on it can be pressed any more, nor what it covers.
            .occlude()
            .relative()
            .w(at.size.width)
            .h(at.size.height)
            .overflow_hidden()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(outline)
            .bg(theme
                .background
                .mix_oklab(theme.popover, 1. - part(gone, 0.3, 1.)))
            .shadow(vec![edge])
            .children(words)
            .child(notice);
        let over_notices = gpui::base::TOP_PRIORITY + 1;
        Some(
            deferred(anchored().position(at.origin).snap_to_window().child(card))
                .with_priority(over_notices),
        )
    }
}
