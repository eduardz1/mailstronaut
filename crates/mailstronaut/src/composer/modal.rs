//! The text of the message under Vim or Helix.
//!
//! Kit's text area keeps the text, the selections and Undo, and takes what is typed. The keys that
//! are commands come here, go to the mode with what the text area has, and the answer goes back.
use gpui::component::input::{
    Escape, Input, InputEvent, InputState, MoveDown, MoveUp, Redo, TextareaState, Undo,
};
use gpui::component::{ActiveTheme as _, Sizable as _, label::Label, tag::Tag, tooltip::Tooltip};
use gpui::{
    Action, AppContext as _, ClipboardItem, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, KeyContext, KeyDownEvent, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
};
use mailstronaut_config::keymap;
use mailstronaut_modal::{
    Mode, Outcome, Question, Selections, Then,
    helix::Helix,
    under_cursor,
    vim::{Held, Key, Vim},
};

use super::Composer;
use crate::keymap::{Modal, Shortcuts, vim_key};

#[derive(Default)]
enum Editor {
    /// Keys are always text.
    #[default]
    Standard,
    Helix(Box<Helix>),
    Vim(Box<Vim>),
}

/// What is asked for below the text, and what was selected before.
struct Asked {
    question: Question,
    before: Selections,
}

/// Selections that were extended by lines, so that the next line counts from the same column.
struct Climb {
    after: Selections,
    /// Where their cursors were before the first line.
    heads: Vec<usize>,
    lines: isize,
}

/// The mode for the text of the message, with what it has to remember.
pub(super) struct Editing {
    editor: Editor,
    asked: Option<Asked>,
    climb: Option<Climb>,
    answer: Entity<InputState>,
    /// What is typed is one step for Undo, which has begun.
    typing: bool,
    _subscriptions: [Subscription; 2],
}

impl Editing {
    pub(super) fn new(
        body: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Composer>,
    ) -> Self {
        let answer = cx.new(|cx| InputState::new(window, cx));
        // What the answer would select is seen while it is written.
        let writing = answer.focus_handle(cx);
        body.update(cx, |body, cx| body.set_selection_focus(Some(writing), cx));
        let answered = cx.subscribe_in(
            &answer,
            window,
            |this: &mut Composer, _, event, window, cx| match event {
                InputEvent::Change => this.try_answer(cx),
                InputEvent::PressEnter { .. } => this.answer(window, cx),
                InputEvent::Blur => this.take_back(cx),
                InputEvent::Focus => {}
            },
        );
        let changed = cx.observe_global_in::<Shortcuts>(window, |this, _, cx| this.adopt_mode(cx));
        Self {
            editor: editor(crate::keymap::mode(cx)),
            asked: None,
            climb: None,
            answer,
            typing: false,
            _subscriptions: [answered, changed],
        }
    }

    /// What typing does. Without a mode it always types.
    fn mode(&self) -> Mode {
        match &self.editor {
            Editor::Standard => Mode::Insert,
            Editor::Helix(helix) => helix.mode(),
            Editor::Vim(vim) => vim.mode(),
        }
    }

    fn is_waiting(&self) -> bool {
        match &self.editor {
            Editor::Standard => false,
            Editor::Helix(helix) => helix.is_waiting(),
            Editor::Vim(vim) => vim.is_waiting(),
        }
    }

    /// Whether the text area takes what is typed.
    pub(super) fn is_text(&self) -> bool {
        self.mode() == Mode::Insert && !self.is_waiting()
    }

    pub(super) const fn is_asked(&self) -> bool {
        self.asked.is_some()
    }

    /// Where the shortcuts are, for those that work only in one of the modes.
    pub(super) fn place(&self) -> KeyContext {
        let mut place = KeyContext::default();
        place.add("MessageBody");
        if !matches!(self.editor, Editor::Standard) {
            let mode = match self.mode() {
                _ if self.is_waiting() => "waiting",
                Mode::Normal => "normal",
                Mode::Select => "select",
                Mode::Insert => "insert",
                Mode::Replace => "replace",
            };
            place.set("mode", mode);
        }
        place
    }

    /// The mode in words, with what was typed of a command.
    fn status(&self) -> Option<String> {
        let begun = match &self.editor {
            Editor::Standard => return None,
            Editor::Helix(helix) => helix.begun(),
            Editor::Vim(vim) => vim
                .recording()
                .map_or_else(String::new, |name| format!("recording @{name}")),
        };
        let mode = match self.mode() {
            Mode::Normal => "Normal",
            Mode::Select if matches!(self.editor, Editor::Vim(_)) => "Visual",
            Mode::Select => "Select",
            Mode::Insert => "Insert",
            Mode::Replace => "Replace",
        };
        Some(format!("{mode} {begun}").trim_end().to_owned())
    }

    /// Another message is in the editor.
    pub(super) fn reset(&mut self) {
        self.asked = None;
        self.typing = false;
        match &mut self.editor {
            Editor::Standard => {}
            Editor::Helix(helix) => helix.reset(),
            Editor::Vim(vim) => vim.reset(),
        }
    }
}

fn editor(mode: keymap::Mode) -> Editor {
    match mode {
        keymap::Mode::Standard => Editor::Standard,
        keymap::Mode::Helix => Editor::Helix(Box::default()),
        keymap::Mode::Vim => Editor::Vim(Box::default()),
    }
}

const fn asks_for(question: Question) -> &'static str {
    match question {
        Question::Search => "Search",
        Question::SearchBack => "Search backwards",
        Question::Select => "Select matches",
        Question::Split => "Split at",
        Question::Keep => "Keep selections with",
        Question::Remove => "Remove selections with",
    }
}

impl Composer {
    /// Take the mode that is set now, if it is another one.
    fn adopt_mode(&mut self, cx: &mut Context<Self>) {
        let editor = editor(crate::keymap::mode(cx));
        if std::mem::discriminant(&editor) != std::mem::discriminant(&self.editing.editor) {
            self.end_typing(cx);
            self.editing.editor = editor;
            self.editing.asked = None;
            cx.notify();
        }
    }

    fn end_typing(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.editing.typing) {
            self.body.update(cx, |body, _| body.end_undo_group());
        }
    }

    /// Hand what the text area has to the mode, and give it back what comes of that.
    fn edit(
        &mut self,
        work: impl FnOnce(
            &mut Editor,
            &str,
            &Selections,
            &dyn Fn() -> Option<String>,
        ) -> Option<Outcome>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settled() {
            return;
        }
        let body = self.body.read(cx);
        let (text, before) = (body.value(), body.selections());
        let clipboard = || cx.read_from_clipboard().and_then(|item| item.text());
        let Some(outcome) = work(&mut self.editing.editor, &text, &before, &clipboard) else {
            return;
        };
        let types = matches!(self.editing.mode(), Mode::Insert | Mode::Replace);
        if types && !self.editing.typing {
            self.editing.typing = true;
            self.body.update(cx, |body, _| body.begin_undo_group());
        }
        if let Some(edit) = outcome.edit {
            if !edit.changes.is_empty() {
                self.rewrite(&edit.changes, edit.selections, window, cx);
            } else if edit.selections != before {
                // Setting them forgets the column that Down and Up go back to.
                self.select(edit.selections, cx);
            }
        }
        if !types {
            self.end_typing(cx);
        }
        if let Some(copied) = outcome.copied {
            cx.write_to_clipboard(ClipboardItem::new_string(copied));
        }
        if let Some(then) = outcome.then {
            self.go_on(then, window, cx);
        }
        cx.notify();
    }

    fn select(&self, selections: Selections, cx: &mut Context<Self>) {
        self.body.update(cx, |body, cx| {
            body.set_selections(selections, cx);
            cx.notify();
        });
    }

    /// Do what only the text area can.
    fn go_on(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        let send =
            |action: &dyn Action, times: usize, window: &mut Window, cx: &mut Context<Self>| {
                for _ in 0..times {
                    window.dispatch_action(action.boxed_clone(), cx);
                }
            };
        match then {
            Then::Undo(times) => send(&Undo, times, window, cx),
            Then::Redo(times) => send(&Redo, times, window, cx),
            Then::Lines(lines) => self.go_lines(lines, window, cx),
            Then::HalfPage(halves) => {
                let rows = self.body.read(cx).visible_row_range();
                let half = rows.map_or(1, |rows| (rows.len() / 2).max(1));
                let half = isize::try_from(half).unwrap_or(1);
                let lines = halves.saturating_mul(half);
                if matches!(self.editing.editor, Editor::Vim(_))
                    && self.editing.mode() == Mode::Select
                {
                    // Vim knows whether it selects letters, lines or a block.
                    let key = if lines > 0 { 'j' } else { 'k' };
                    self.letters(&format!("{}{key}", lines.unsigned_abs()), window, cx);
                } else {
                    self.go_lines(lines, window, cx);
                }
            }
            Then::Ask(question) => {
                let before = self.body.read(cx).selections();
                self.editing.asked = Some(Asked { question, before });
                self.editing.answer.update(cx, |answer, cx| {
                    answer.set_value("", window, cx);
                    answer.focus(window, cx);
                });
            }
        }
    }

    /// Move by lines as they are on the screen, which only the text area knows. It moves cursors and
    /// remembers the column they came from, but not for selections: their cursors move alone, and
    /// what is between them and where they began is selected afterwards.
    fn go_lines(&mut self, mut lines: isize, window: &mut Window, cx: &mut Context<Self>) {
        let body = self.body.read(cx);
        let (text, before) = (body.value(), body.selections());
        let selecting = self.editing.mode() == Mode::Select;
        let mut heads: Vec<_> = before
            .iter()
            .map(|(range, reversed)| under_cursor(&text, range, *reversed).start)
            .collect();
        let climbed = self.editing.climb.take();
        let climbed = climbed.filter(|climb| selecting && climb.after == before);
        if let Some(climb) = &climbed {
            heads.clone_from(&climb.heads);
            lines = lines.saturating_add(climb.lines);
        }
        // There are no more lines on the screen than letters.
        let most = isize::try_from(text.len() + 1).unwrap_or(isize::MAX);
        lines = lines.clamp(-most, most);
        let carets: Selections = heads.iter().map(|head| (*head..*head, false)).collect();
        if carets != before {
            self.select(carets, cx);
        }
        for _ in 0..lines.unsigned_abs() {
            if lines > 0 {
                window.dispatch_action(Box::new(MoveDown), cx);
            } else {
                window.dispatch_action(Box::new(MoveUp), cx);
            }
        }
        if !selecting {
            return;
        }
        let this = cx.entity().downgrade();
        window.defer(cx, move |_, cx| {
            _ = this.update(cx, |this, cx| {
                if this.body.read(cx).value() != text {
                    return;
                }
                let moved = this.body.read(cx).selections();
                let after = between(&text, &before, &moved).unwrap_or_else(|| before.clone());
                this.select(after.clone(), cx);
                // At an end of the text there is no further line to count.
                this.editing.climb = if after == before {
                    climbed
                } else {
                    Some(Climb {
                        after,
                        heads,
                        lines,
                    })
                };
            });
        });
    }

    /// A key that a shortcut gives to the mode.
    pub(super) fn run_modal(
        &mut self,
        action: &Modal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            Modal::Helix(command) => self.edit(
                |editor, text, selections, clipboard| {
                    let Editor::Helix(helix) = editor else {
                        return None;
                    };
                    if helix.reads_clipboard(*command) {
                        helix.set_clipboard(clipboard().unwrap_or_default());
                    }
                    Some(helix.run(*command, text, selections))
                },
                window,
                cx,
            ),
            Modal::Vim(keys) => {
                for key in keys {
                    self.press(*key, window, cx);
                }
            }
        }
    }

    fn press(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(
            |editor, text, selections, clipboard| {
                let Editor::Vim(vim) = editor else {
                    return None;
                };
                Some(vim.press(key, text, selections, clipboard))
            },
            window,
            cx,
        );
    }

    /// A key that no shortcut has.
    pub(super) fn key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let held = key.modifiers.control || key.modifiers.alt || key.modifiers.platform;
        let is_text = self.editing.is_text();
        match self.editing.editor {
            Editor::Standard => {}
            Editor::Helix(_) => {
                let typed = key.key_char.as_deref().filter(|_| !is_text && !held);
                if let Some(typed) = typed {
                    cx.stop_propagation();
                    self.letters(typed, window, cx);
                }
            }
            Editor::Vim(_) => {
                let text = is_text && !key.modifiers.control && key.key != "escape";
                let key = vim_key(key).filter(|_| !text && !key.modifiers.platform);
                if let Some(key) = key {
                    cx.stop_propagation();
                    self.press(key, window, cx);
                }
            }
        }
    }

    /// Letters that are not for the text, from a key or from an input method.
    pub(super) fn letters(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        for letter in typed.chars() {
            if matches!(self.editing.editor, Editor::Vim(_)) {
                let mut one = [0; 4];
                let one = &*letter.encode_utf8(&mut one);
                if let Some(key) = Key::new(one, Some(one), Held::default()) {
                    self.press(key, window, cx);
                }
                continue;
            }
            self.edit(
                |editor, text, selections, _| match editor {
                    Editor::Helix(helix) => Some(helix.take(letter, text, selections)),
                    _ => None,
                },
                window,
                cx,
            );
        }
    }

    /// Show what the answer so far would select.
    fn try_answer(&self, cx: &mut Context<Self>) {
        let Some(asked) = &self.editing.asked else {
            return;
        };
        let expression = self.editing.answer.read(cx).value();
        let text = self.body.read(cx).value();
        let found = match &self.editing.editor {
            Editor::Helix(helix) => {
                helix.preview(asked.question, &expression, &text, &asked.before)
            }
            // Vim has no way to try, but where to go is the same.
            _ => Helix::default().preview(asked.question, &expression, &text, &asked.before),
        };
        self.select(found.unwrap_or_else(|| asked.before.clone()), cx);
    }

    fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asked) = self.editing.asked.take() else {
            return;
        };
        let expression = self.editing.answer.read(cx).value();
        self.select(asked.before, cx);
        self.body.update(cx, |body, cx| body.focus(window, cx));
        self.edit(
            |editor, text, selections, clipboard| match editor {
                Editor::Standard => None,
                Editor::Helix(helix) => {
                    Some(helix.answer(asked.question, &expression, text, selections))
                }
                Editor::Vim(vim) if expression.is_empty() => Some(vim.cancel(text, selections)),
                Editor::Vim(vim) => Some(vim.answer(&expression, text, selections, clipboard)),
            },
            window,
            cx,
        );
    }

    /// Nothing is to be found after all.
    fn take_back(&mut self, cx: &mut Context<Self>) {
        let Some(asked) = self.editing.asked.take() else {
            return;
        };
        if let Editor::Vim(vim) = &mut self.editing.editor {
            vim.cancel(&self.body.read(cx).value(), &asked.before);
        }
        self.select(asked.before, cx);
        cx.notify();
    }

    /// The line that asks for an expression.
    pub(super) fn question(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let name = asks_for(self.editing.asked.as_ref()?.question);
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_2()
                .px_6()
                .py_1()
                .border_t_1()
                .border_color(cx.theme().border)
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.take_back(cx);
                    this.body.update(cx, |body, cx| body.focus(window, cx));
                }))
                .child(
                    Label::new(name)
                        .flex_none()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
                .child(Input::new(&self.editing.answer).small().aria_label(name)),
        )
    }

    /// The mode, for the bar.
    pub(super) fn mode_label(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let status = self.editing.status()?;
        let types = matches!(self.editing.mode(), Mode::Insert | Mode::Replace);
        let colors = cx.theme();
        let (tag, color, about) = if types {
            let about = "What you type is text. Escape makes keys commands again.";
            (Tag::primary().outline(), colors.primary, about)
        } else {
            let about = "Keys are commands. Press i to type. The editing mode is under Settings → Keyboard.";
            (Tag::secondary(), colors.foreground, about)
        };
        Some(
            div()
                .id("editing-mode")
                .flex_none()
                .px_2()
                .tooltip(move |window, cx| Tooltip::new(about).build(window, cx))
                .child(
                    tag.small()
                        .child(Label::new(status).id("editing-mode-name").text_color(color)),
                ),
        )
    }
}

/// What is selected from where each selection began to where its cursor is now, both letters
/// included. Nothing, if two cursors met.
fn between(text: &str, before: &Selections, now: &Selections) -> Option<Selections> {
    let pairs = before.iter().zip(now);
    let selections = pairs.map(|((range, reversed), (cursor, _))| {
        let began = under_cursor(text, range, !reversed);
        let cursor = under_cursor(text, &(cursor.start..cursor.start), false);
        let reversed = cursor.start < began.start;
        let range = began.start.min(cursor.start)..began.end.max(cursor.end);
        (range, reversed)
    });
    (before.len() == now.len()).then(|| selections.collect())
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::*;

    #[test]
    fn a_selection_keeps_the_letter_it_began_with() {
        let text = "one\ntwo\nsix";
        let grown = |before: Range<usize>, reversed, cursor: usize| {
            let now = vec![(cursor..cursor, false)];
            between(text, &vec![(before, reversed)], &now).expect("one")[0].clone()
        };
        assert_eq!(grown(4..6, false, 9), (4..10, false));
        assert_eq!(grown(4..6, false, 1), (1..5, true), "past where it began");
        assert_eq!(grown(1..5, true, 0), (0..5, true));
        assert_eq!(grown(1..5, true, 9), (4..10, false));
        assert_eq!(grown(4..5, false, 4), (4..5, false));
    }
}
