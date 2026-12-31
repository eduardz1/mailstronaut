//! What an action does to the text.

use modalkit::{
    actions::{CursorAction, EditAction, Editable as _, EditorAction},
    editing::{
        context::{EditContext, EditContextBuilder, Resolve as _},
        cursor::{Cursor, CursorGroup, CursorState},
        rope::{CharOff, EditRope},
        store::{RegisterCell, RegisterPutFlags},
    },
    prelude::*,
};

use super::{Vim, object};
use crate::{STEP, outwards};

/// The register that stands for the clipboard. What is in it goes to the field, and comes from it.
const CLIPBOARD: Register = Register::Named('+');

impl Vim {
    pub(super) fn edit(
        &mut self,
        action: &EditorAction,
        context: EditContext,
        clipboard: &dyn Fn() -> Option<String>,
    ) {
        let register = context.get_register();
        let outside = matches!(
            register,
            Some(Register::SelectionClipboard | Register::SelectionPrimary)
        );
        let context = if outside {
            self.set_clipboard(clipboard().unwrap_or_default());
            EditContextBuilder::from(context)
                .register(Some(CLIPBOARD))
                .build()
        } else {
            context
        };
        let before = outside.then(|| self.clipboard());
        match action {
            EditorAction::Cursor(CursorAction::Split(_)) => {
                self.counted = self.text.get_followers(self.cursors).is_empty();
            }
            EditorAction::Cursor(CursorAction::Close(_)) if std::mem::take(&mut self.counted) => {
                let first = self.text.get_leader(self.cursors);
                let others = self.text.get_followers(self.cursors);
                let last = others.into_iter().fold(first, Ord::max);
                let group = CursorGroup::new(CursorState::Location(last), Vec::new());
                self.text.set_group(self.cursors, group);
            }
            _ => {}
        }
        let found = self.object(action, &context);
        let action = found.as_ref().unwrap_or(action);
        if self.indent(action, &context) {
            return;
        }
        let lines = self.text.get().get_lines();
        let place = (self.cursors, &self.view, &context);
        // What cannot be done leaves all as it is. Vim would beep.
        _ = self.text.editor_command(action, &place, &mut self.store);
        let deletes = matches!(action, EditorAction::Edit(what, _)
            if matches!(context.resolve(what), EditAction::Delete(..)));
        if deletes && self.text.get().get_lines() < lines && self.took_lines() {
            self.go(MoveType::FirstWord(MoveDir1D::Next), 0);
        }
        if let Some(before) = before {
            let after = self.clipboard();
            if after != before {
                self.copied = Some(after);
            }
        }
    }

    /// Select the word or paragraph an action is about, and say what to do with the selection.
    fn object(&mut self, action: &EditorAction, context: &EditContext) -> Option<EditorAction> {
        let EditorAction::Edit(what, EditTarget::Range(object, around, count)) = action else {
            return None;
        };
        let leader = self.text.get_leader(self.cursors);
        let rope = self.text.get();
        let at = rope.cursor_to_offset(&leader);
        let times = context.resolve(count);
        let (range, shape) = object::find(&self.has(), at.into(), object, *around, times)?;
        let [first, last] =
            [range.start, range.end - 1].map(|place| rope.offset_to_cursor(CharOff::from(place)));
        let state = CursorState::Selection(last, first, shape);
        let group = CursorGroup::new(state, Vec::new());
        self.text.set_group(self.cursors, group);
        Some(EditorAction::Edit(what.clone(), EditTarget::Selection))
    }

    /// Move lines further in or out, which `modalkit` leaves open. Copying says which lines.
    fn indent(&mut self, action: &EditorAction, context: &EditContext) -> bool {
        let EditorAction::Edit(what, target) = action else {
            return false;
        };
        let (inwards, times) = match context.resolve(what) {
            EditAction::Indent(IndentChange::Increase(times)) => (true, context.resolve(&times)),
            EditAction::Indent(IndentChange::Decrease(times)) => (false, context.resolve(&times)),
            _ => return false,
        };
        let copy = EditAction::Yank(CLIPBOARD.into(), RegisterUpdateStyle::Replace.into());
        let copy = EditorAction::Edit(copy.into(), target.clone());
        self.set_clipboard(String::new());
        let place = (self.cursors, &self.view, context);
        _ = self.text.editor_command(&copy, &place, &mut self.store);
        let count = self.clipboard().lines().count().max(1);
        let first = self.text.get_leader(self.cursors).y;
        let step = STEP.repeat(times);
        let text = self.has();
        let lines = text.split('\n').enumerate().map(|(line, text)| {
            if text.is_empty() || !(first..first + count).contains(&line) {
                text.to_owned()
            } else if inwards {
                format!("{step}{text}")
            } else {
                outwards(text, times).to_owned()
            }
        });
        let text = lines.collect::<Vec<_>>().join("\n");
        self.text.set_text(format!("{text}\n"));
        let there = CursorState::Location(Cursor::new(first, 0));
        let group = CursorGroup::new(there, Vec::new());
        self.text.set_group(self.cursors, group);
        self.go(MoveType::FirstWord(MoveDir1D::Next), 0);
        true
    }

    /// Whether what was deleted last is whole lines, after which Vim goes to the first word.
    fn took_lines(&self) -> bool {
        let taken = self.store.registers.get(&Register::Unnamed);
        taken.is_ok_and(|taken| taken.shape == TargetShape::LineWise)
    }

    pub(super) fn go(&mut self, motion: MoveType, count: usize) {
        let context = EditContext::default();
        let place = (self.cursors, &self.view, &context);
        let target = EditTarget::Motion(motion, Count::Exact(count));
        let action = EditorAction::Edit(EditAction::Motion.into(), target);
        _ = self.text.editor_command(&action, &place, &mut self.store);
    }

    pub(super) fn set_clipboard(&mut self, text: String) {
        let shape = if text.ends_with('\n') {
            TargetShape::LineWise
        } else {
            TargetShape::CharWise
        };
        let cell = RegisterCell::new(shape, EditRope::from(text));
        let registers = &mut self.store.registers;
        // Only registers that are none to write to refuse this.
        _ = registers.put(&CLIPBOARD, cell, RegisterPutFlags::NOTEXT);
    }

    pub(super) fn clipboard(&self) -> String {
        let cell = self.store.registers.get(&CLIPBOARD);
        cell.map_or_else(|_| String::new(), |cell| cell.value.to_string())
    }
}
