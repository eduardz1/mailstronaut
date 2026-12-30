//! Vim, by `modalkit`.
//!
//! It has a text of its own, which is brought in line with the one of the field before each key.
//! What was typed since then is given to it as keys, so that it can do that again.

mod edit;
mod letters;
mod object;

use modalkit::{
    actions::{Action, CommandBarAction, EditorAction, HistoryAction, Jumpable as _, PromptAction},
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    editing::{
        application::EmptyInfo,
        buffer::{CursorGroupId, EditBuffer},
        context::{EditContext, Resolve as _},
        cursor::{Cursor, CursorGroup, CursorState},
        key::KeyManager,
        rope::CharOff,
        store::Store,
    },
    env::vim::keybindings::{VimBindings, VimMachine},
    key::TerminalKey,
    keybindings::BindingMachine as _,
    prelude::*,
};

use letters::Letters;

use crate::{Edit, Mode, Outcome, Question, Selections, Then, merged, typing::typed};

/// More than this is not typed again by `.`, as Vim is told of each letter.
const MOST: usize = 2000;

/// A key, as Vim knows it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Key(TerminalKey);

/// The keys held down with another one.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Held {
    /// Ctrl.
    pub control: bool,
    /// Alt.
    pub alt: bool,
    /// Shift.
    pub shift: bool,
}

impl Key {
    /// A key by the name it has in `keymap.nix`, and what it types if it types something.
    #[must_use]
    pub fn new(name: &str, types: Option<&str>, held: Held) -> Option<Self> {
        let mut held_down = KeyModifiers::NONE;
        held_down.set(KeyModifiers::CONTROL, held.control);
        held_down.set(KeyModifiers::ALT, held.alt);
        held_down.set(KeyModifiers::SHIFT, held.shift);
        let one = |text: &str| {
            let mut letters = text.chars();
            letters.next().filter(|_| letters.next().is_none())
        };
        let code = match name {
            "escape" => KeyCode::Esc,
            "enter" => KeyCode::Enter,
            "tab" if held.shift => KeyCode::BackTab,
            "tab" => KeyCode::Tab,
            "space" => KeyCode::Char(' '),
            "backspace" => KeyCode::Backspace,
            "delete" => KeyCode::Delete,
            "insert" => KeyCode::Insert,
            "left" => KeyCode::Left,
            "right" => KeyCode::Right,
            "up" => KeyCode::Up,
            "down" => KeyCode::Down,
            "home" => KeyCode::Home,
            "end" => KeyCode::End,
            "pageup" => KeyCode::PageUp,
            "pagedown" => KeyCode::PageDown,
            name => {
                let letter = types.filter(|_| !held.control && !held.alt).and_then(one);
                if let Some(letter) = letter {
                    return Some(Self::typing(letter));
                }
                KeyCode::Char(one(name)?)
            }
        };
        Some(Self(KeyEvent::new(code, held_down).into()))
    }

    /// The key that types this.
    fn typing(letter: char) -> Self {
        let code = match letter {
            '\n' => KeyCode::Enter,
            '\t' => KeyCode::Tab,
            letter => KeyCode::Char(letter),
        };
        Self(code.into())
    }
}

/// Vim, for one text.
pub struct Vim {
    keys: KeyManager<TerminalKey, Action, RepeatType>,
    store: Store<EmptyInfo>,
    text: EditBuffer<EmptyInfo>,
    letters: Letters,
    cursors: CursorGroupId,
    view: ViewportContext<Cursor>,
    /// What the field has selected since the last key.
    given: Selections,
    /// What an answer is for.
    asked: Option<(Action, EditContext)>,
    /// Whether the last key was only a part of a command.
    waiting: bool,
    /// Whether what is typed is typed as often as a count said, by a cursor for each time.
    counted: bool,
    then: Option<Then>,
    copied: Option<String>,
}

impl Default for Vim {
    fn default() -> Self {
        let mut text = EditBuffer::new(String::new());
        let cursors = text.create_group();
        Self {
            keys: KeyManager::new(object::keys()),
            store: Store::new(()),
            text,
            letters: Letters::default(),
            cursors,
            view: ViewportContext::default(),
            given: vec![(0..0, false)],
            asked: None,
            waiting: false,
            counted: false,
            then: None,
            copied: None,
        }
    }
}

impl Vim {
    /// What typing does now.
    #[must_use]
    pub fn mode(&self) -> Mode {
        match self.keys.get_cursor_hint().get_insert_style() {
            Some(InsertStyle::Insert) => Mode::Insert,
            Some(InsertStyle::Replace) => Mode::Replace,
            None if self.selecting() => Mode::Select,
            None => Mode::Normal,
        }
    }

    fn selecting(&self) -> bool {
        let mode = self.keys.show_mode().unwrap_or_default();
        mode.contains("VISUAL") || mode.contains("SELECT")
    }

    /// Whether the next key is for a command that has begun.
    #[must_use]
    pub const fn is_waiting(&self) -> bool {
        self.waiting
    }

    /// The register that keys are recorded into.
    #[must_use]
    pub fn recording(&self) -> Option<String> {
        let mode = self.keys.show_mode()?;
        let register = mode.split_once("recording @")?.1;
        Some(register.trim_end_matches(')').to_owned())
    }

    /// Take a key, with what is in the clipboard for a command that wants to know.
    pub fn press(
        &mut self,
        key: Key,
        text: &str,
        selections: &Selections,
        clipboard: &dyn Fn() -> Option<String>,
    ) -> Outcome {
        let letters = std::mem::take(&mut self.letters);
        let selections = letters.hide_places(text, selections);
        let text = letters.hide(text);
        let clipboard = || clipboard().map(|text| letters.hide(&text));
        self.follow(&text, &selections);
        self.keys.input_key(key.0);
        self.waiting = !self.work(&clipboard);
        let outcome = self.outcome(&text, &selections);
        let outcome = Outcome {
            edit: outcome.edit.map(|edit| letters.show_edit(&text, edit)),
            copied: outcome.copied.map(|copied| letters.show(&copied)),
            then: outcome.then,
        };
        self.letters = letters;
        outcome
    }

    /// Take the expression that was asked for.
    pub fn answer(
        &mut self,
        expression: &str,
        text: &str,
        selections: &Selections,
        clipboard: &dyn Fn() -> Option<String>,
    ) -> Outcome {
        let small = !expression.chars().any(char::is_uppercase);
        self.text.set_ignorecase(small);
        let expression = self.letters.hide(expression);
        let registers = &mut self.store.registers;
        registers.set_last_command(CommandType::Search, expression);
        let enter = Key::typing('\n');
        self.press(enter, text, selections, clipboard)
    }

    /// Give the question up.
    pub fn cancel(&mut self, text: &str, selections: &Selections) -> Outcome {
        self.press(Key(KeyCode::Esc.into()), text, selections, &|| None)
    }

    /// Be as before the first key, in another text. Registers stay.
    pub fn reset(&mut self) {
        let store = std::mem::replace(&mut self.store, Store::new(()));
        // What is in a register is hidden like the text.
        let letters = std::mem::take(&mut self.letters);
        *self = Self {
            store,
            letters,
            ..Self::default()
        };
    }

    fn has(&self) -> String {
        let mut text = self.text.get_text();
        // Vim ends every line, and the field has none after the last.
        if text.ends_with('\n') {
            text.pop();
        }
        text
    }

    /// Have the text and the cursors of the field.
    fn follow(&mut self, text: &str, selections: &Selections) {
        let has = self.has();
        if has == text {
            if *selections != self.given {
                self.look(text, selections);
            }
            return;
        }
        let typed = self.mode() == Mode::Insert && self.type_again(&has, text, selections);
        if !typed {
            self.text.set_text(format!("{text}\n"));
        } else if self.has() != text {
            // The field has yet to get what a count adds to it.
            return;
        }
        self.look(text, selections);
    }

    /// Type what was typed into the field, and say whether that has the same result. After a count
    /// there is a cursor for each time, all at one place, where the field has only one.
    fn type_again(&mut self, old: &str, new: &str, selections: &Selections) -> bool {
        let mut cursors = self.text.get_followers(self.cursors);
        cursors.push(self.text.get_leader(self.cursors));
        let rope = self.text.get();
        let places = cursors.iter().map(|cursor| rope.cursor_to_offset(cursor));
        let mut places: Vec<_> = places.collect();
        places.sort_unstable();
        let mut places: Vec<_> = places
            .into_iter()
            .map(|place| byte(old, place.into()))
            .collect();
        let times = places.len();
        places.dedup();
        let end = selections.iter().map(|(range, _)| range.end).min();
        let typed = end.and_then(|end| typed(old, new, &places, end));
        let Some(typed) = typed.filter(|typed| typed.text.len() < MOST) else {
            return false;
        };
        let gone = std::iter::repeat_n(Key(KeyCode::Backspace.into()), typed.before).chain(
            std::iter::repeat_n(Key(KeyCode::Delete.into()), typed.after),
        );
        for key in gone.chain(typed.text.chars().map(Key::typing)) {
            self.keys.input_key(key.0);
            self.work(&|| None);
        }
        let has = self.has();
        let [place] = places[..] else {
            return has == new;
        };
        let (before, after) = old.split_at(place);
        let is_there = place + typed.text.len();
        has == new
            || *selections == [(is_there..is_there, false)]
                && has == format!("{before}{}{after}", typed.text.repeat(times))
    }

    /// Have the cursors where the field has them, which is where someone clicked or dragged.
    fn look(&mut self, text: &str, selections: &Selections) {
        let selects = selections.iter().any(|(range, _)| !range.is_empty());
        if selects && self.mode() == Mode::Normal {
            self.keys.input_key(Key::typing('v').0);
            self.work(&|| None);
        } else if !selects && self.mode() == Mode::Select {
            self.keys.input_key(KeyCode::Esc.into());
            self.work(&|| None);
        }
        let rope = self.text.get();
        let cursor = |at: usize| {
            let before = text.get(..at).unwrap_or(text);
            rope.offset_to_cursor(CharOff::from(before.chars().count()))
        };
        let mut states = selections.iter().map(|(range, reversed)| {
            if range.is_empty() {
                return CursorState::Location(cursor(range.start));
            }
            let last = text
                .get(range.clone())
                .and_then(|text| text.chars().next_back());
            let last = range.end - last.map_or(0, char::len_utf8);
            let (head, anchor) = if *reversed {
                (range.start, last)
            } else {
                (last, range.start)
            };
            CursorState::Selection(cursor(head), cursor(anchor), TargetShape::CharWise)
        });
        let Some(leader) = states.next() else { return };
        let group = CursorGroup::new(leader, states.collect());
        self.text.set_group(self.cursors, group);
    }

    /// Do what the keys come to, and say whether they came to something.
    fn work(&mut self, clipboard: &dyn Fn() -> Option<String>) -> bool {
        let (mut did, mut again, mut typed) = (false, false, false);
        while let Some((action, context)) = self.keys.pop() {
            did = true;
            again |= matches!(action, Action::Repeat(_));
            match &action {
                Action::Editor(EditorAction::InsertText(_)) => typed = true,
                Action::Editor(EditorAction::Edit(..)) => typed = false,
                _ => {}
            }
            self.act(action, context, clipboard);
        }
        // What `.` does again ends before the step back that leaving Insert makes.
        if again && typed && self.mode() == Mode::Normal {
            self.go(MoveType::Column(MoveDir1D::Previous, false), 1);
        }
        did
    }

    fn act(
        &mut self,
        action: Action,
        context: EditContext,
        clipboard: &dyn Fn() -> Option<String>,
    ) {
        match action {
            Action::Editor(EditorAction::History(HistoryAction::Undo(count))) => {
                self.then = Some(Then::Undo(context.resolve(&count)));
            }
            Action::Editor(EditorAction::History(HistoryAction::Redo(count))) => {
                self.then = Some(Then::Redo(context.resolve(&count)));
            }
            Action::Editor(action) => self.edit(&action, context, clipboard),
            Action::Macro(action) => {
                // One that fails is not run, as in Vim.
                _ = self.keys.macro_command(&action, &context, &mut self.store);
            }
            Action::Repeat(what) => self.keys.repeat(what, Some(context)),
            Action::Jump(list, direction, count) => {
                let count = context.resolve(&count);
                let context = (self.cursors, &self.view, &context);
                _ = self.text.jump(list, direction, count, &context);
            }
            Action::Scroll(ScrollStyle::Direction2D(direction, size, _)) => {
                let halves = match size {
                    ScrollSize::HalfPage => 1,
                    ScrollSize::Page => 2,
                    ScrollSize::Cell => return,
                };
                self.then = match direction {
                    MoveDir2D::Down => Some(Then::HalfPage(halves)),
                    MoveDir2D::Up => Some(Then::HalfPage(-halves)),
                    MoveDir2D::Left | MoveDir2D::Right => None,
                };
            }
            Action::CommandBar(CommandBarAction::Focus(_, CommandType::Search, action)) => {
                let back = context.get_search_regex_dir() == MoveDir1D::Previous;
                self.then = Some(Then::Ask(if back {
                    Question::SearchBack
                } else {
                    Question::Search
                }));
                self.asked = Some((*action, context));
            }
            // There are no commands to write out.
            Action::CommandBar(CommandBarAction::Focus(..)) => {
                self.keys.input_key(KeyCode::Esc.into());
            }
            Action::Prompt(PromptAction::Submit) => {
                if let Some((action, context)) = self.asked.take() {
                    self.act(action, context, clipboard);
                }
            }
            Action::Prompt(PromptAction::Abort(_)) => self.asked = None,
            _ => {}
        }
    }

    fn outcome(&mut self, text: &str, selections: &Selections) -> Outcome {
        let has = self.has();
        let given = self.selections(&has);
        self.given = merged(&given);
        let changes = changes(text, &has);
        let edit = (!changes.is_empty() || self.given != *selections).then_some(Edit {
            changes,
            selections: given,
        });
        Outcome {
            edit,
            copied: self.copied.take(),
            then: self.then.take(),
        }
    }

    /// What Vim has selected, the main cursor first.
    fn selections(&mut self, text: &str) -> Selections {
        let leader = self.text.get_leader(self.cursors);
        let selecting = self.mode() == Mode::Select;
        let main = self.text.get_leader_selection(self.cursors);
        let rope = self.text.get();
        let place = |cursor: &Cursor| byte(text, rope.cursor_to_offset(cursor).into());
        let line = |line: usize| byte(text, rope.offset_of_line(line).into());
        // The letter there belongs to the selection.
        let after = |at: usize| {
            let letter = text.get(at..).and_then(|rest| rest.chars().next());
            at + letter.map_or(0, char::len_utf8)
        };
        let Some((start, end, shape)) = main.filter(|_| selecting) else {
            let caret = |cursor: &Cursor| {
                let at = place(cursor);
                (at..at, false)
            };
            let followers = self.text.get_followers(self.cursors);
            return std::iter::once(caret(&leader))
                .chain(followers.iter().map(caret))
                .collect();
        };
        let back = leader == start && start != end;
        match shape {
            TargetShape::CharWise => vec![(place(&start)..after(place(&end)), back)],
            TargetShape::LineWise => vec![(line(start.y)..line(end.y + 1), back)],
            TargetShape::BlockWise => {
                let (left, right) = (start.x.min(end.x), start.x.max(end.x));
                let mut rows: Selections = (start.y..=end.y)
                    .filter_map(|row| {
                        let first = line(row);
                        let content = text.get(first..)?.lines().next().unwrap_or_default();
                        let mut letters = content.char_indices().skip(left);
                        let from = first + letters.next()?.0;
                        let mut letters = content.char_indices().skip(right);
                        let to = letters
                            .next()
                            .map_or(content.len(), |(at, letter)| at + letter.len_utf8());
                        Some((from..first + to, false))
                    })
                    .collect();
                if !back && !rows.is_empty() {
                    rows.rotate_right(1);
                }
                if rows.is_empty() {
                    let at = place(&leader);
                    rows.push((at..at, false));
                }
                rows
            }
        }
    }
}

/// Where the character with this number begins.
fn byte(text: &str, place: usize) -> usize {
    let mut letters = text.char_indices();
    letters.nth(place).map_or(text.len(), |(at, _)| at)
}

/// What to replace for the one text to become the other. Where the lines stay, each of them is
/// looked at by itself, so that what is between two changes keeps its emphasis.
fn changes(old: &str, new: &str) -> Vec<(std::ops::Range<usize>, String)> {
    if old == new {
        return Vec::new();
    }
    if old.matches('\n').count() != new.matches('\n').count() {
        return Vec::from_iter(change(old, new, 0));
    }
    let mut start = 0;
    let lines = old.split('\n').zip(new.split('\n'));
    let lines = lines.filter_map(|(old, new)| {
        let at = start;
        start += old.len() + 1;
        change(old, new, at)
    });
    lines.collect()
}

fn change(old: &str, new: &str, at: usize) -> Option<(std::ops::Range<usize>, String)> {
    let same = |(one, other): &(char, char)| one == other;
    let ahead = old.chars().zip(new.chars()).take_while(same);
    let ahead: usize = ahead.map(|(letter, _)| letter.len_utf8()).sum();
    let (old, new) = (&old[ahead..], &new[ahead..]);
    let behind = old.chars().rev().zip(new.chars().rev()).take_while(same);
    let behind: usize = behind.map(|(letter, _)| letter.len_utf8()).sum();
    let (old, new) = (&old[..old.len() - behind], &new[..new.len() - behind]);
    let start = at + ahead;
    (old != new).then(|| (start..start + old.len(), new.to_owned()))
}

#[cfg(test)]
mod tests;
