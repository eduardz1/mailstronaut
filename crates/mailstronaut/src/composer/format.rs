//! Emphasis and lists in the message being written, on top of Kit's plain text area.

use std::{
    collections::VecDeque,
    hash::{BuildHasher as _, RandomState},
    ops::Range,
};

use gpui::assets::IconName;
use gpui::component::{
    Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Redo, TextDecoration, Textarea, Undo},
    separator::Separator,
};
use gpui::{
    Action, Context, FontStyle, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StrikethroughStyle, Styled as _, UnderlineStyle, Window, div,
    px,
};
use mailstronaut_mail::rich::{self, Edits, List, MARKS, Mark, Style, Styles};
use mailstronaut_modal::Selections;

use super::Composer;
use crate::keymap::hint;

/// How many earlier states of the text keep their formatting for Undo and Redo.
const REMEMBERED: usize = 100;

gpui::actions!(
    mailstronaut,
    [
        #[derive(Eq)]
        /// Write in bold, or not any more.
        Bold,
        #[derive(Eq)]
        /// Write in italics, or not any more.
        Italic,
        #[derive(Eq)]
        /// Underline, or not any more.
        Underline,
        #[derive(Eq)]
        /// Strike through, or not any more.
        Strikethrough,
        #[derive(Eq)]
        /// Make the lines a list with bullets, or none again.
        BulletedList,
        #[derive(Eq)]
        /// Make the lines a list with numbers, or none again.
        NumberedList,
        #[derive(Eq)]
        /// Go on with the list the cursor is in.
        NextItem,
        #[derive(Eq)]
        /// Remove the mark of the item the cursor is at the start of.
        LeaveItem,
        #[derive(Eq)]
        /// Put the item one level further in.
        ItemInwards,
        #[derive(Eq)]
        /// Put the item one level further out.
        ItemOutwards
    ]
);

/// What the buttons show about the place the cursor is in.
#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct Look {
    style: Style,
    list: Option<List>,
}

#[derive(Default)]
pub(super) struct Formatting {
    look: Look,
    /// A style chosen without a selection, for what is typed next at this place.
    next: Option<(usize, Style)>,
    /// The formatting of recent texts, by their hash. The text area only restores text.
    past: VecDeque<(u64, Styles)>,
    hasher: RandomState,
    /// The next change comes from Undo or Redo.
    restoring: bool,
}

impl Formatting {
    /// The formatting after the text was changed by hand.
    pub(super) fn follow(
        &mut self,
        styles: &Styles,
        old: &str,
        new: &str,
        cursors: &[usize],
    ) -> Styles {
        let next = self.next.take();
        if std::mem::take(&mut self.restoring) {
            let hash = self.hasher.hash_one(new);
            if let Some((_, styles)) = self.past.iter().rev().find(|(past, _)| *past == hash) {
                return styles.clone();
            }
        }
        self.remember(old, styles);
        let mut styles = styles.clone();
        for (range, length) in rich::differences(old, new, cursors).iter().rev() {
            let style = match next {
                Some((at, style)) if at == range.start && range.is_empty() => style,
                _ => styles.typed(range),
            };
            styles.replaced(range, *length, style);
        }
        self.remember(new, &styles);
        styles
    }

    fn remember(&mut self, text: &str, styles: &Styles) {
        if styles.is_empty() && self.past.is_empty() {
            return;
        }
        let hash = self.hasher.hash_one(text);
        self.past.retain(|(past, _)| *past != hash);
        self.past.push_back((hash, styles.clone()));
        if self.past.len() > REMEMBERED {
            self.past.pop_front();
        }
    }
}

fn decoration(range: Range<usize>, style: Style) -> TextDecoration {
    TextDecoration::new(
        range,
        HighlightStyle {
            font_weight: style.has(Mark::Bold).then_some(FontWeight::BOLD),
            font_style: style.has(Mark::Italic).then_some(FontStyle::Italic),
            underline: style.has(Mark::Underline).then(|| UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            }),
            strikethrough: style.has(Mark::Strikethrough).then(|| StrikethroughStyle {
                thickness: px(1.),
                ..Default::default()
            }),
            ..Default::default()
        },
    )
}

impl Composer {
    /// Draw the formatting of the open message over its text.
    pub(super) fn show_styles(&mut self, cx: &mut Context<Self>) {
        let decorations = self.draft.as_ref().map_or_else(Vec::new, |draft| {
            let styles = draft.content.styles.iter();
            styles
                .map(|(range, style)| decoration(range, style))
                .collect()
        });
        self.body
            .update(cx, |body, cx| body.set_decorations(decorations, cx));
        self.look_again(cx);
    }

    /// Another message is in the editor.
    pub(super) fn reset_formatting(&mut self, cx: &mut Context<Self>) {
        self.formatting = Formatting::default();
        self.editing.reset();
        self.show_styles(cx);
    }

    /// Bring the buttons in line with the cursor.
    pub(super) fn look_again(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else { return };
        let body = self.body.read(cx);
        let content = &draft.content;
        // A change that `edited` has yet to hear of.
        if *body.value() != content.body {
            return;
        }
        let selection = body.selected_range();
        if self
            .formatting
            .next
            .is_some_and(|(at, _)| selection != (at..at))
        {
            self.formatting.next = None;
        }
        let style = if selection.is_empty() {
            self.formatting.next.map_or_else(
                || content.styles.before(selection.start),
                |(_, style)| style,
            )
        } else {
            MARKS.iter().fold(Style::default(), |style, (mark, _)| {
                style.with(*mark, content.styles.all(&selection, *mark))
            })
        };
        let look = Look {
            style,
            list: rich::list_at(&content.body, &selection),
        };
        if look != self.formatting.look {
            self.formatting.look = look;
            cx.notify();
        }
    }

    /// A list begins as soon as its first mark is typed.
    pub(super) fn begin_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else { return };
        let cursor = self.body.read(cx).cursor();
        if let Some(edits) = rich::begun(&draft.content.body, cursor) {
            self.change_text(&edits, window, cx);
        }
    }

    fn toggle_mark(&mut self, mark: Mark, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let selection = self.body.read(cx).selected_range();
        let on = !self.formatting.look.style.has(mark);
        let Some(draft) = &mut self.draft else { return };
        if selection.is_empty() {
            let style = self.formatting.look.style.with(mark, on);
            self.formatting.next = Some((selection.start, style));
            self.look_again(cx);
        } else {
            draft.content.styles.mark(&selection, mark, on);
            draft.revision = draft.revision.saturating_add(1);
            self.formatting
                .remember(&draft.content.body, &draft.content.styles);
            self.show_styles(cx);
            self.schedule_autosave(cx);
        }
        self.body.update(cx, |body, cx| body.focus(window, cx));
    }

    fn toggle_list(&mut self, list: List, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(draft) = &self.draft else { return };
        let selection = self.body.read(cx).selected_range();
        let edits = rich::toggle(&draft.content.body, &selection, list);
        self.change_text(&edits, window, cx);
        self.body.update(cx, |body, cx| body.focus(window, cx));
    }

    /// Let a key edit the list the cursor is in. Without a list it does what it always does.
    fn in_list(
        &mut self,
        change: impl FnOnce(&str, &Range<usize>) -> Option<Edits>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edits = self
            .draft
            .as_ref()
            .filter(|_| !self.busy())
            .and_then(|draft| change(&draft.content.body, &self.body.read(cx).selected_range()));
        match edits {
            Some(edits) => self.change_text(&edits, window, cx),
            None => cx.propagate(),
        }
    }

    /// Edit the text for the user, as one step of Undo, and take its formatting along.
    pub(super) fn change_text(
        &mut self,
        edits: &Edits,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = self.body.read(cx).selected_range();
        let moved = rich::moved(selection.start, edits)..rich::moved(selection.end, edits);
        // A mark is not part of the words, so it is never emphasised.
        let plain = |_: &Styles, _: &Range<usize>| Style::default();
        self.replace_text(edits, vec![(moved, false)], plain, window, cx);
    }

    /// Edit the text for a mode, with the emphasis that typing there has.
    pub(super) fn rewrite(
        &mut self,
        edits: &Edits,
        selections: Selections,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text(edits, selections, Styles::typed, window, cx);
    }

    fn replace_text(
        &mut self,
        edits: &Edits,
        selections: Selections,
        style: impl Fn(&Styles, &Range<usize>) -> Style,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = &mut self.draft else { return };
        let content = &mut draft.content;
        self.formatting.remember(&content.body, &content.styles);
        let text = self.body.update(cx, |body, cx| {
            body.begin_undo_group();
            for (range, text) in edits.iter().rev() {
                body.set_selected_range(range.clone(), cx);
                body.replace(text.clone(), window, cx);
            }
            body.set_selections(selections, cx);
            body.end_undo_group();
            body.value().to_string()
        });
        for (range, text) in edits.iter().rev() {
            let style = style(&content.styles, range);
            content.styles.replaced(range, text.len(), style);
        }
        content.body = text;
        self.formatting.remember(&content.body, &content.styles);
        draft.revision = draft.revision.saturating_add(1);
        self.show_styles(cx);
        self.schedule_autosave(cx);
        cx.notify();
    }

    /// The formatting changed after the text did, as part of the same step.
    pub(super) fn keep_styles(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else { return };
        self.formatting
            .remember(&draft.content.body, &draft.content.styles);
        self.show_styles(cx);
    }

    pub(super) fn text_area(&self, cx: &Context<Self>) -> impl IntoElement {
        div()
            .key_context(self.editing.place())
            .relative()
            .size_full()
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(Self::run_modal))
            .capture_action(cx.listener(|this, _: &Undo, _, _| this.formatting.restoring = true))
            .capture_action(cx.listener(|this, _: &Redo, _, _| this.formatting.restoring = true))
            .on_action(cx.listener(|this, _: &Bold, window, cx| {
                this.toggle_mark(Mark::Bold, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Italic, window, cx| {
                this.toggle_mark(Mark::Italic, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Underline, window, cx| {
                this.toggle_mark(Mark::Underline, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Strikethrough, window, cx| {
                this.toggle_mark(Mark::Strikethrough, window, cx);
            }))
            .on_action(cx.listener(|this, _: &BulletedList, window, cx| {
                this.toggle_list(List::Bullets, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NumberedList, window, cx| {
                this.toggle_list(List::Numbers, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextItem, window, cx| {
                this.in_list(
                    |text, at| at.is_empty().then(|| rich::enter(text, at.start))?,
                    window,
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &LeaveItem, window, cx| {
                this.in_list(
                    |text, at| at.is_empty().then(|| rich::backspace(text, at.start))?,
                    window,
                    cx,
                );
            }))
            .on_action(cx.listener(|this, _: &ItemInwards, window, cx| {
                this.in_list(|text, at| rich::shift(text, at, true), window, cx);
            }))
            .on_action(cx.listener(|this, _: &ItemOutwards, window, cx| {
                this.in_list(|text, at| rich::shift(text, at, false), window, cx);
            }))
            .child(
                Textarea::new(&self.body)
                    .appearance(false)
                    .bordered(false)
                    .aria_label("Message body")
                    .accessibility_id("message-body")
                    .h_full()
                    .w_full()
                    .disabled(self.settled()),
            )
            .children(self.block_caret(cx))
    }

    pub(super) fn format_buttons(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (busy, look) = (self.busy(), self.formatting.look);
        let button = |id, icon, name: &'static str, hint: SharedString, on| {
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .selected(on)
                .accessibility_label(name)
                .tooltip(hint)
                .disabled(busy)
        };
        let mark = |id, icon, name, action: &dyn Action, mark: Mark| {
            button(id, icon, name, hint(name, action, cx), look.style.has(mark)).on_click(
                cx.listener(move |this, _, window, cx| this.toggle_mark(mark, window, cx)),
            )
        };
        let list = |id, icon, name, typed: &str, list: List| {
            let typed = format!("{name} · {typed}").into();
            button(id, icon, name, typed, look.list == Some(list)).on_click(
                cx.listener(move |this, _, window, cx| this.toggle_list(list, window, cx)),
            )
        };
        div()
            .flex()
            .items_center()
            .gap_0p5()
            .child(mark("bold", IconName::Bold, "Bold", &Bold, Mark::Bold))
            .child(mark(
                "italic",
                IconName::Italic,
                "Italic",
                &Italic,
                Mark::Italic,
            ))
            .child(mark(
                "underline",
                IconName::Underline,
                "Underline",
                &Underline,
                Mark::Underline,
            ))
            .child(mark(
                "strikethrough",
                IconName::Strikethrough,
                "Strikethrough",
                &Strikethrough,
                Mark::Strikethrough,
            ))
            .child(Separator::vertical().h_4().mx_1())
            .child(list(
                "bullets",
                IconName::List,
                "Bulleted list",
                "- and a space",
                List::Bullets,
            ))
            .child(list(
                "numbers",
                IconName::ListOrdered,
                "Numbered list",
                "1. and a space",
                List::Numbers,
            ))
    }
}
