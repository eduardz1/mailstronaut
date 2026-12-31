//! Helix, by its own library `helix-core`.
//!
//! The library knows how to move, select and change. What a command is made of, Helix has in its
//! terminal program, and it is here for the commands that make sense in a message.

mod change;
mod command;
mod insert;
mod keys;
mod page;
mod select;

pub use command::Command;
pub use keys::KEYS;

use std::collections::HashMap;

use helix_core::{Rope, Selection, Transaction, textobject::TextObject};
use helix_stdx::rope::{Config, Regex, RegexBuilder};

use crate::{Mode, Outcome, Question, Selections, Then, merged, typing::Typed};
use change::Paste;
use insert::Session;
use page::{Page, written};
use select::Find;

/// A command that goes on with the next character.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Waiting {
    Find(Find),
    Object(TextObject),
    Replace,
    Register,
    Surround,
    Unsurround,
    /// For the pair to replace, then for the one to have there.
    Resurround(Option<char>),
}

/// What `helix::repeat_last_motion` does again.
#[derive(Clone, Copy)]
enum Motion {
    Find(Find, char),
    Object(TextObject, char),
}

/// Helix, for one text.
#[derive(Default)]
pub struct Helix {
    mode: Mode,
    count: Option<usize>,
    register: Option<char>,
    waiting: Option<Waiting>,
    registers: HashMap<char, Vec<String>>,
    motion: Option<Motion>,
    session: Option<Session>,
    again: Option<(Command, usize, Typed)>,
    copied: Option<String>,
    apart: Option<Apart>,
}

/// Selections that touch, which Helix keeps apart and the text field does not.
struct Apart {
    text: Rope,
    seen: Selections,
    selection: Selection,
}

/// What a command comes to: a change, what is selected after it, and what is left to the field.
#[derive(Default)]
struct Step {
    change: Option<Transaction>,
    selection: Option<Selection>,
    then: Option<Then>,
}

impl From<Selection> for Step {
    fn from(selection: Selection) -> Self {
        Self {
            selection: Some(selection),
            ..Self::default()
        }
    }
}

impl From<Transaction> for Step {
    fn from(change: Transaction) -> Self {
        Self {
            change: Some(change),
            ..Self::default()
        }
    }
}

impl From<Then> for Step {
    fn from(then: Then) -> Self {
        Self {
            then: Some(then),
            ..Self::default()
        }
    }
}

/// The register of what was copied last.
const LAST: char = '"';
const CLIPBOARD: char = '+';
const SEARCHED: char = '/';
/// What is put there is gone.
const NOWHERE: char = '_';
/// More than anyone means, and few enough to do at once.
const MOST: usize = 9999;

impl Helix {
    /// What typing does now.
    #[must_use]
    pub const fn mode(&self) -> Mode {
        self.mode
    }

    /// Whether the next character is for a command that has begun.
    #[must_use]
    pub const fn is_waiting(&self) -> bool {
        self.waiting.is_some()
    }

    /// What was typed of a command so far: a count, or a register.
    #[must_use]
    pub fn begun(&self) -> String {
        let register = self.register.map(|name| format!("\"{name}"));
        let count = self.count.map(|count| count.to_string());
        register.into_iter().chain(count).collect()
    }

    /// Whether this may paste what is in the clipboard, so that [`Helix::set_clipboard`] has to be
    /// told of it before.
    #[must_use]
    pub fn reads_clipboard(&self, command: Command) -> bool {
        self.register.is_some_and(is_clipboard)
            || matches!(
                command,
                Command::PasteClipboardAfter
                    | Command::PasteClipboardBefore
                    | Command::ReplaceSelectionsWithClipboard
            )
    }

    /// What is in the clipboard.
    pub fn set_clipboard(&mut self, text: String) {
        self.registers.insert(CLIPBOARD, vec![text]);
    }

    /// Do what a key is bound to.
    pub fn run(&mut self, command: Command, text: &str, selections: &Selections) -> Outcome {
        let page = self.page(text, selections);
        let was = self.mode;
        self.waiting = None;
        let step = self.act(command, &page);
        let goes_on = self.waiting.is_some() || command == Command::SelectRegister;
        if !goes_on {
            (self.count, self.register) = (None, None);
        }
        self.finish(&page, step, was)
    }

    /// Take a character that is bound to nothing: a part of a count, or what a command waits for.
    pub fn take(&mut self, character: char, text: &str, selections: &Selections) -> Outcome {
        let Some(waiting) = self.waiting.take() else {
            let digit = character
                .to_digit(10)
                .and_then(|digit| digit.try_into().ok());
            // Without a count before it, a zero is none.
            if let Some(digit) = digit.filter(|digit: &usize| *digit > 0 || self.count.is_some()) {
                self.count = Some((self.count.unwrap_or(0) * 10 + digit).min(MOST));
            } else {
                (self.count, self.register) = (None, None);
            }
            return Outcome::default();
        };
        let page = self.page(text, selections);
        let was = self.mode;
        let step = self.go_on(waiting, character, &page);
        if self.waiting.is_none() && self.register.is_none() {
            self.count = None;
        }
        self.finish(&page, step, was)
    }

    /// What an expression that was asked for would select. Nothing, for one that does not match or
    /// cannot be understood.
    #[must_use]
    pub fn preview(
        &self,
        question: Question,
        expression: &str,
        text: &str,
        selections: &Selections,
    ) -> Option<Selections> {
        let page = self.page(text, selections);
        let selection = self.answered(question, expression, &page)?;
        Some(written(&page.rope, &selection, self.mode))
    }

    fn answered(&self, question: Question, expression: &str, page: &Page) -> Option<Selection> {
        let compiled = compiled(expression)?;
        let extend = self.mode == Mode::Select;
        let text = page.rope.slice(..);
        select::answered(question, text, &page.selection, &compiled, extend)
    }

    /// Take the expression that was asked for.
    pub fn answer(
        &mut self,
        question: Question,
        expression: &str,
        text: &str,
        selections: &Selections,
    ) -> Outcome {
        self.registers.insert(SEARCHED, vec![expression.to_owned()]);
        let page = self.page(text, selections);
        let answered = self.answered(question, expression, &page);
        let step = answered.map_or_else(Step::default, Step::from);
        self.finish(&page, step, self.mode)
    }

    /// Be as before the first key, in another text. What was copied stays.
    pub fn reset(&mut self) {
        let registers = std::mem::take(&mut self.registers);
        *self = Self {
            registers,
            ..Self::default()
        };
    }

    /// What the text field has. Where it made one of several selections, they are still known here.
    fn page(&self, text: &str, selections: &Selections) -> Page {
        let apart = self.apart.as_ref();
        let apart = apart.filter(|apart| apart.seen == *selections && apart.text == *text);
        apart.map_or_else(
            || Page::read(text, selections, self.mode == Mode::Insert),
            |apart| Page {
                rope: apart.text.clone(),
                selection: apart.selection.clone(),
            },
        )
    }

    fn finish(&mut self, page: &Page, step: Step, was: Mode) -> Outcome {
        let nothing = Transaction::new(&page.rope);
        let changes = step.change.is_some();
        let change = step.change.unwrap_or(nothing);
        if changes && self.mode == Mode::Select {
            self.mode = Mode::Normal;
        }
        let selection = step.selection.or_else(|| change.selection().cloned());
        let edit = (changes || selection.is_some() || self.mode != was).then(|| {
            let mapped = || page.selection.clone().map(change.changes());
            let selection = selection.unwrap_or_else(mapped);
            let (edit, text) = page.edit(&change, &selection, self.mode);
            let seen = merged(&edit.selections);
            self.apart = (seen.len() < edit.selections.len()).then_some(Apart {
                text,
                seen,
                selection,
            });
            edit
        });
        Outcome {
            edit,
            copied: self.copied.take(),
            then: step.then,
        }
    }

    fn act(&mut self, command: Command, page: &Page) -> Step {
        let (rope, selection) = (&page.rope, &page.selection);
        let (count, extend) = (self.count, self.mode == Mode::Select);
        let times = count.unwrap_or(1);
        let lines = isize::try_from(times).unwrap_or(1);
        match command {
            Command::NormalMode => self.rest(page),
            Command::SelectMode => {
                self.mode = if extend { Mode::Normal } else { Mode::Select };
                Step::default()
            }
            Command::InsertMode
            | Command::AppendMode
            | Command::InsertAtLineStart
            | Command::InsertAtLineEnd
            | Command::OpenBelow
            | Command::OpenAbove
            | Command::ChangeSelection
            | Command::ChangeSelectionNoyank => self.begin(command, page, times),
            Command::RepeatLastInsert => self.repeat(page),
            Command::MoveVisualLineDown => Then::Lines(lines).into(),
            Command::MoveVisualLineUp => Then::Lines(-lines).into(),
            Command::PageCursorHalfDown => Then::HalfPage(lines).into(),
            Command::PageCursorHalfUp => Then::HalfPage(-lines).into(),
            Command::Undo => Then::Undo(times).into(),
            Command::Redo => Then::Redo(times).into(),
            Command::Search => Then::Ask(Question::Search).into(),
            Command::Rsearch => Then::Ask(Question::SearchBack).into(),
            Command::SelectRegex => Then::Ask(Question::Select).into(),
            Command::SplitSelection => Then::Ask(Question::Split).into(),
            Command::KeepSelections => Then::Ask(Question::Keep).into(),
            Command::RemoveSelections => Then::Ask(Question::Remove).into(),
            Command::SearchNext | Command::SearchPrev => {
                self.search_again(page, times, command == Command::SearchNext)
            }
            Command::SearchSelection | Command::SearchSelectionDetectWordBoundaries => {
                let whole = command == Command::SearchSelectionDetectWordBoundaries;
                self.search_for(page, whole);
                Step::default()
            }
            Command::DeleteSelection => {
                self.yank(page);
                change::made(command, rope, selection, times).map_or_else(Step::default, Step::from)
            }
            Command::Yank => {
                self.yank(page);
                self.mode = Mode::Normal;
                Step::default()
            }
            Command::YankToClipboard => {
                self.register = Some(CLIPBOARD);
                self.yank(page);
                self.mode = Mode::Normal;
                Step::default()
            }
            Command::YankMainSelectionToClipboard => {
                let main = selection.primary().fragment(rope.slice(..)).into_owned();
                self.keep(CLIPBOARD, vec![main]);
                self.mode = Mode::Normal;
                Step::default()
            }
            Command::PasteAfter
            | Command::PasteBefore
            | Command::ReplaceWithYanked
            | Command::PasteClipboardAfter
            | Command::PasteClipboardBefore
            | Command::ReplaceSelectionsWithClipboard => self.paste(command, page, times),
            Command::RepeatLastMotion => self
                .motion
                .map_or_else(Step::default, |motion| self.motion(motion, page, times)),
            _ => {
                if let Some(waiting) = waits(command) {
                    self.waiting = Some(waiting);
                    return Step::default();
                }
                if let Some(change) = change::made(command, rope, selection, times) {
                    return change.into();
                }
                if let Some(selection) = select::changed(command, rope, selection, times) {
                    return selection.into();
                }
                let text = rope.slice(..);
                let moved =
                    |range| select::moved(command, text, range, count, extend).unwrap_or(range);
                selection.clone().transform(moved).into()
            }
        }
    }

    fn go_on(&mut self, waiting: Waiting, character: char, page: &Page) -> Step {
        let (rope, selection) = (&page.rope, &page.selection);
        let times = self.count.unwrap_or(1);
        match waiting {
            Waiting::Find(find) => self.motion(Motion::Find(find, character), page, times),
            Waiting::Object(what) => self.motion(Motion::Object(what, character), page, times),
            Waiting::Replace => change::replaced(rope, selection, character).into(),
            Waiting::Register => {
                self.register = Some(character);
                Step::default()
            }
            Waiting::Surround => change::surrounded(rope, selection, character).into(),
            Waiting::Unsurround => change::pairs(rope, selection, character, times)
                .map_or_else(Step::default, |places| {
                    change::surrounded_again(rope, &places, None).into()
                }),
            Waiting::Resurround(None) => {
                let found = change::pairs(rope, selection, character, times);
                self.waiting = found.map(|_| Waiting::Resurround(Some(character)));
                Step::default()
            }
            Waiting::Resurround(Some(pair)) => change::pairs(rope, selection, pair, times)
                .map_or_else(Step::default, |places| {
                    change::surrounded_again(rope, &places, Some(character)).into()
                }),
        }
    }

    fn motion(&mut self, motion: Motion, page: &Page, times: usize) -> Step {
        self.motion = Some(motion);
        let extend = self.mode == Mode::Select;
        let text = page.rope.slice(..);
        let moved = |range| match motion {
            Motion::Find(find, character) => find.select(text, range, character, times, extend),
            Motion::Object(what, character) => select::object(text, range, what, character, times),
        };
        page.selection.clone().transform(moved).into()
    }

    /// Put something into a register.
    fn keep(&mut self, register: char, values: Vec<String>) {
        if is_clipboard(register) {
            self.copied = Some(values.join("\n"));
        } else if register != NOWHERE {
            self.registers.insert(register, values);
        }
    }

    fn yank(&mut self, page: &Page) {
        let texts = page.selection.fragments(page.rope.slice(..));
        let texts = texts.map(std::borrow::Cow::into_owned).collect();
        self.keep(self.register.unwrap_or(LAST), texts);
    }

    fn paste(&self, command: Command, page: &Page, times: usize) -> Step {
        let (paste, from) = match command {
            Command::PasteAfter => (Paste::After, None),
            Command::PasteBefore => (Paste::Before, None),
            Command::PasteClipboardAfter => (Paste::After, Some(CLIPBOARD)),
            Command::PasteClipboardBefore => (Paste::Before, Some(CLIPBOARD)),
            Command::ReplaceSelectionsWithClipboard => (Paste::Over, Some(CLIPBOARD)),
            _ => (Paste::Over, None),
        };
        let from = from.or(self.register).unwrap_or(LAST);
        let from = if is_clipboard(from) { CLIPBOARD } else { from };
        self.registers
            .get(&from)
            .and_then(|values| change::pasted(&page.rope, &page.selection, values, paste, times))
            .map_or_else(Step::default, Step::from)
    }

    fn search_again(&self, page: &Page, times: usize, forward: bool) -> Step {
        let last = self
            .registers
            .get(&SEARCHED)
            .and_then(|values| values.first());
        let Some(expression) = last.and_then(|last| compiled(last)) else {
            return Step::default();
        };
        let extend = self.mode == Mode::Select;
        let text = page.rope.slice(..);
        let mut selection = page.selection.clone();
        for _ in 0..times {
            let found = select::found(text, &selection, &expression, forward, extend);
            let Some(found) = found else { break };
            selection = found;
        }
        selection.into()
    }

    fn search_for(&mut self, page: &Page, whole: bool) {
        let text = page.rope.slice(..);
        let in_word = |place: Option<usize>| {
            let letter = place.and_then(|place| text.get_char(place));
            letter.is_some_and(helix_core::chars::char_is_word)
        };
        let edge = |place: usize| {
            let there = in_word(Some(place)) != in_word(place.checked_sub(1));
            if whole && there { "\\b" } else { "" }
        };
        let mut wanted: Vec<String> = page
            .selection
            .iter()
            .map(|range| {
                let word = helix_core::regex::escape(&range.fragment(text));
                format!("{}{word}{}", edge(range.from()), edge(range.to()))
            })
            .collect();
        wanted.dedup();
        self.registers.insert(SEARCHED, vec![wanted.join("|")]);
    }
}

const fn is_clipboard(register: char) -> bool {
    matches!(register, '+' | '*')
}

/// A command that needs another character.
const fn waits(command: Command) -> Option<Waiting> {
    Some(match command {
        Command::FindNextChar => Waiting::Find(Find {
            forward: true,
            with: true,
        }),
        Command::FindTillChar => Waiting::Find(Find {
            forward: true,
            with: false,
        }),
        Command::FindPrevChar => Waiting::Find(Find {
            forward: false,
            with: true,
        }),
        Command::TillPrevChar => Waiting::Find(Find {
            forward: false,
            with: false,
        }),
        Command::SelectTextobjectInner => Waiting::Object(TextObject::Inside),
        Command::SelectTextobjectAround => Waiting::Object(TextObject::Around),
        Command::Replace => Waiting::Replace,
        Command::SelectRegister => Waiting::Register,
        Command::SurroundAdd => Waiting::Surround,
        Command::SurroundReplace => Waiting::Resurround(None),
        Command::SurroundDelete => Waiting::Unsurround,
        _ => return None,
    })
}

/// Capital letters matter where there are some.
fn compiled(expression: &str) -> Option<Regex> {
    let small = !expression.chars().any(char::is_uppercase);
    let config = Config::new().case_insensitive(small).multi_line(true);
    let expression = Some(expression).filter(|expression| !expression.is_empty())?;
    RegexBuilder::new().syntax(config).build(expression).ok()
}

#[cfg(test)]
mod tests;
