//! The cursor where keys are commands: a block on the letter it is on. What an input method writes
//! there is a command as well, so it does not reach the text.

use std::ops::Range;

use gpui::component::ActiveTheme as _;
use gpui::{
    Bounds, ContentMask, Context, ElementInputHandler, EntityInputHandler, Focusable as _,
    IntoElement, Pixels, Point, Styled as _, UTF16Selection, Window, canvas, fill,
};

use mailstronaut_modal::under_cursor;

use super::Composer;

impl Composer {
    /// What lies over the text area then. It is painted after it, so it is the one that is asked.
    pub(super) fn block_caret(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.editing.is_text() {
            return None;
        }
        // What an answer would select is often one letter, which is a cursor.
        let asked = self.editing.is_asked();
        let (this, body) = (cx.entity(), self.body.clone());
        let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, cx: &mut gpui::App| {
            let state = body.read(cx);
            let focus = state.focus_handle(cx);
            let focused = focus.is_focused(window);
            if !focused && !asked {
                return;
            }
            let text = state.value();
            let carets = state.selections().into_iter().enumerate().filter_map(
                |(place, (range, reversed))| {
                    let letter = under_cursor(&text, &range, reversed);
                    let mut caret = state.range_to_bounds(&(letter.start..letter.start))?;
                    let next = state.range_to_bounds(&letter);
                    let same_line = next.filter(|next| next.size.height <= caret.size.height * 1.5);
                    let width = same_line.map_or(Pixels::ZERO, |next| next.size.width);
                    // The end of a line has no width of its own.
                    caret.size.width = if width > Pixels::ZERO {
                        width
                    } else {
                        caret.size.height * 0.4
                    };
                    // The main cursor stands out from the others.
                    Some((caret, if place == 0 { 0.5 } else { 0.25 }))
                },
            );
            let carets: Vec<_> = carets.collect();
            let color = cx.theme().caret;
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for (caret, strength) in carets {
                    window.paint_quad(fill(caret, color.opacity(strength)));
                }
            });
            if focused {
                window.handle_input(&focus, ElementInputHandler::new(bounds, this), cx);
            }
        };
        Some(canvas(|_, _, _| (), paint).absolute().inset_0())
    }
}

impl EntityInputHandler for Composer {
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.letters(text, window, cx);
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        false
    }

    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        None
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        _: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        None
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
