//! Words and paragraphs as things to work on. `modalkit` has the keys for them, but takes "a word"
//! without its space, and does not know paragraphs. Helix knows both.

use helix_core::{Range, Rope, textobject};
use modalkit::{
    env::vim::{VimMode, keybindings::InputStep},
    keybindings::{EdgeEvent, EdgeRepeat, InputBindings as _},
};

use super::{EditorAction, EmptyInfo, Key, RangeType, TargetShape, VimBindings, VimMachine};
use crate::vim::{Count, EditTarget, Specifier, TerminalKey, WordStyle};

/// The keys of Vim, where these say whether what is around is meant as well.
pub(super) fn keys() -> VimMachine<TerminalKey> {
    let mut keys = VimMachine::empty();
    VimBindings::default().setup(&mut keys);
    let objects = [
        ('w', RangeType::Word(WordStyle::Little)),
        ('W', RangeType::Word(WordStyle::Big)),
        ('p', RangeType::Paragraph),
    ];
    for (key, object) in objects {
        for (which, around) in [('i', false), ('a', true)] {
            let path = [which, key].map(|key| {
                let key = EdgeEvent::Key(Key::typing(key).0);
                (EdgeRepeat::Once, key)
            });
            let target = EditTarget::Range(object.clone(), around, Count::Contextual);
            let action = EditorAction::Edit(Specifier::Contextual, target);
            let step = InputStep::<EmptyInfo>::new().actions(vec![action.into()]);
            keys.add_mapping(VimMode::Visual, &path, &step);
            let step = step.goto(VimMode::Normal);
            keys.add_mapping(VimMode::OperationPending, &path, &step);
        }
    }
    keys
}

/// Where an object is, as characters, if it is one of these.
pub(super) fn find(
    text: &str,
    at: usize,
    object: &RangeType,
    around: bool,
    times: usize,
) -> Option<(std::ops::Range<usize>, TargetShape)> {
    let what = if around {
        textobject::TextObject::Around
    } else {
        textobject::TextObject::Inside
    };
    let rope = Rope::from_str(text);
    let text = rope.slice(..);
    let space = |place: usize| {
        text.get_char(place)
            .is_some_and(|letter| " \t".contains(letter))
    };
    text.get_char(at)?;
    let cursor = Range::new(at, at + 1).min_width_1(text);
    let (range, shape) = match object {
        RangeType::Word(style @ (WordStyle::Little | WordStyle::Big)) => {
            let word = |place: Range, what| {
                textobject::textobject_word(text, place, what, times, *style == WordStyle::Big)
            };
            let range = if space(at) {
                // Between two words it is the space, and the word after it.
                let start = (0..at).rev().take_while(|place| space(*place)).last();
                let end = (at..text.len_chars()).find(|place| !space(*place));
                let end = end.unwrap_or_else(|| text.len_chars());
                let next = word(Range::new(end, end), textobject::TextObject::Inside);
                Range::new(
                    start.unwrap_or(at),
                    if around { next.to().max(end) } else { end },
                )
            } else {
                word(cursor, what)
            };
            (range, TargetShape::CharWise)
        }
        RangeType::Paragraph => {
            let range = textobject::textobject_paragraph(text, cursor, what, times);
            (range, TargetShape::LineWise)
        }
        _ => return None,
    };
    (!range.is_empty()).then(|| (range.from()..range.to(), shape))
}
