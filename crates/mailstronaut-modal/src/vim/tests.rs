use super::*;

/// A text field with Vim. The cursor is written as `|`, before the letter it is on, and what is
/// selected is between `[` and `]`.
struct Field {
    vim: Vim,
    text: String,
    selections: Selections,
    then: Vec<Then>,
    clipboard: Option<String>,
}

impl Field {
    fn new(text: &str) -> Self {
        let at = text.find('|').expect("a cursor");
        Self {
            vim: Vim::default(),
            text: text.replacen('|', "", 1),
            selections: vec![(at..at, false)],
            then: Vec::new(),
            clipboard: None,
        }
    }

    /// Press keys written as in Vim.
    fn press(&mut self, keys: &str) -> &mut Self {
        let mut rest = keys;
        while let Some(first) = rest.chars().next() {
            let (key, after) = match rest.strip_prefix('<').and_then(|rest| rest.split_once('>')) {
                Some((name, after)) => (name, after),
                None => rest.split_at(first.len_utf8()),
            };
            rest = after;
            let (name, control) = key
                .strip_prefix("C-")
                .map_or((key, false), |key| (key, true));
            let name = match name {
                "esc" => "escape",
                "cr" => "enter",
                "bs" => "backspace",
                name => name,
            };
            let types = Some(name).filter(|name| name.chars().count() == 1);
            let held = Held {
                control,
                ..Held::default()
            };
            let native = self.vim.mode() == Mode::Insert && !self.vim.is_waiting();
            match (native, types.or_else(|| (name == "enter").then_some("\n"))) {
                (true, Some(text)) if !control => self.types(text),
                _ => {
                    let key = Key::new(name, types, held).expect("a key");
                    self.key(key);
                }
            }
        }
        self
    }

    fn key(&mut self, key: Key) {
        let clipboard = self.clipboard.clone();
        let (text, before) = (&self.text, &self.selections);
        let outcome = self.vim.press(key, text, before, &|| clipboard.clone());
        self.adopt(outcome);
    }

    /// What the text field does by itself.
    fn types(&mut self, text: &str) {
        let mut places: Vec<_> = (0..self.selections.len()).collect();
        places.sort_by_key(|place| self.selections[*place].0.start);
        for (before, place) in places.into_iter().enumerate() {
            let at = self.selections[place].0.start + before * text.len();
            self.text.insert_str(at, text);
            self.selections[place].0 = at + text.len()..at + text.len();
        }
    }

    fn adopt(&mut self, outcome: Outcome) {
        if let Some(edit) = outcome.edit {
            for (range, text) in edit.changes.iter().rev() {
                self.text.replace_range(range.clone(), text);
            }
            self.selections = merged(&edit.selections);
        }
        self.then.extend(outcome.then);
        self.clipboard = outcome.copied.or_else(|| self.clipboard.take());
    }

    fn shown(&self) -> String {
        let mut marks: Vec<(usize, char)> = Vec::new();
        for (range, _) in &self.selections {
            if range.is_empty() {
                marks.push((range.start, '|'));
            } else {
                marks.extend([(range.start, '['), (range.end, ']')]);
            }
        }
        marks.sort_unstable();
        let mut text = self.text.clone();
        for (at, mark) in marks.into_iter().rev() {
            text.insert(at, mark);
        }
        text
    }
}

#[track_caller]
fn test(before: &str, keys: &str, after: &str) {
    let mut field = Field::new(before);
    field.press(keys);
    assert_eq!(field.shown(), after, "{before:?} {keys}");
}

#[test]
fn the_cursor_moves() {
    test("|one two three", "w", "one |two three");
    test("|one two three", "2w", "one two |three");
    test("|one two three", "e", "on|e two three");
    test("one two |three", "b", "one |two three");
    test("|one\ntwo\nthree", "G", "one\ntwo\n|three");
    test("one\ntwo\n|three", "gg", "|one\ntwo\nthree");
    test("|one two", "$", "one tw|o");
    test("  one |two", "^", "  |one two");
    test("|one two", "ft", "one |two");
    test("|one two two", "ft;", "one two |two");
    test("|(one) two", "%", "(one|) two");
}

#[test]
fn a_line_that_is_shorter_does_not_lose_the_column() {
    test(
        "one tw|o\nsix\nthree four",
        "jj",
        "one two\nsix\nthree |four",
    );
}

#[test]
fn an_operator_takes_a_motion_or_an_object() {
    test("|one two three", "dw", "|two three");
    test("|one two three", "d2w", "|three");
    test("one |two three", "D", "one| ");
    test("one\n|two\nthree", "dd", "one\n|three");
    test("one\n|two", "dd", "|one");
    test("one\n  two\nth|ree", "dd", "one\n  |two");
    test("on|e\n  two\nthree", "dd", "  |two\nthree");
    test("a (one |two) b", "di(", "a (|) b");
    test("a \"one |two\" b", "ci\"six<esc>", "a \"si|x\" b");
    test("one |two three", "diw", "one | three");
    test("one |two three", "daw", "one |three");
    test("one two| three", "caw. <esc>", "one two.| ");
    test("|one two three", "dawcawsix <esc>.", "sixsix| ");
    test("one\ntw|o\n\nsix\nten", "dap", "|six\nten");
    test("one\ntw|o\n\nsix", "yipP", "|one\ntwo\none\ntwo\n\nsix");
    test("one |two three", "vawd", "one |three");
    test("|one two", "xx", "|e two");
    test("|one\ntwo", "J", "one| two");
    test("|one two", "g~w", "|ONE two");
    test("|one\ntwo", ">>.", "        |one\ntwo");
    test("|one\n\ntwo", ">G", "    |one\n\n    two");
    test("|one\n  two\nsix", "Vj2><<", "    |one\n          two\nsix");
}

#[test]
fn typing_begins_and_ends() {
    test("one |two", "ivery <esc>", "one very| two");
    test("on|e two", "a!<esc>", "one|! two");
    test("|one two", "A!<esc>", "one two|!");
    test("  one t|wo", "Ia <esc>", "  a| one two");
    test("|one\nthree", "otwo<esc>", "one\ntw|o\nthree");
    test("one\n|three", "Otwo<esc>", "one\ntw|o\nthree");
    test("|one two", "cwsix<esc>", "si|x two");
    test("|one two", "3ia<esc>", "aa|aone two");
    test("|one two", "2ia <esc>.", "a aa a|  one two");
    test("one |two", "2Asix<esc>", "one twosixsi|x");
    test("|one two", "3i<esc>", "|one two");
    test("|one two", "Rsix<esc>", "si|x two");
    test("one|", "ia\nb<esc>", "onea\n|b");
}

#[test]
fn a_change_is_done_again() {
    test("|one two three", "cwsix<esc>w.", "six si|x three");
    test("|one two three", "dw.", "|three");
    test("|one\ntwo", "A!<esc>j.", "one!\ntwo|!");
    test("on|e\ntwo", "a<bs><bs>x<esc>", "o|x\ntwo");
}

#[test]
fn what_is_deleted_or_copied_can_be_pasted() {
    test("|one two", "dwep", "twoone| ");
    test("|one\ntwo", "ddp", "two\n|one");
    test("|one\ntwo", "yyP", "|one\none\ntwo");
    test("|one two", "\"aywdw\"aP", "one| two");
    test("|xp", "xp", "p|x");
}

#[test]
fn text_is_selected() {
    test("|one two", "ve", "[one] two");
    test(
        "|one two",
        "vey$p",
        "one twoone tw|o".replace("one tw|o", "on|e").as_str(),
    );
    test("one |two", "viwd", "one| ");
    test("|one\ntwo\nthree", "Vj", "[one\ntwo\n]three");
    test("|one\ntwo\nthree", "Vjd", "|three");
    test("|one\ntwo", "vjo<esc>", "|one\ntwo");
    test("o|ne\ntwo", "<C-v>jl", "o[ne]\nt[wo]");
    test("o|ne\ntwo\nsix", "<C-v>jd", "o|e\nto\nsix");
    test("|one\ntwo\nsix", "<C-v>jI- <esc>", "-| one\n- two\nsix");
}

#[test]
fn a_mark_and_a_macro_are_kept() {
    test("|one two", "maw`a", "|one two");
    test("|one\ntwo\nsix", "qaA!<esc>jq@a", "one!\ntwo!\nsi|x");
    let mut field = Field::new("|one");
    field.press("qb");
    assert_eq!(field.vim.recording().as_deref(), Some("b"));
}

#[test]
fn the_clipboard_is_the_one_of_the_field() {
    let mut field = Field::new("|one two");
    field.press("\"+yw");
    assert_eq!(field.clipboard.as_deref(), Some("one "));
    field.clipboard = Some("six".into());
    field.press("\"+P");
    assert_eq!(field.text, "sixone two");
    field.press("i<C-r>+<esc>");
    assert_eq!(field.text, "sisixxone two");
}

#[test]
fn what_the_field_can_do_is_left_to_it() {
    let mut field = Field::new("|one two");
    field.press("dw2u<C-r><C-d><C-u>");
    let then = [
        Then::Undo(2),
        Then::Redo(1),
        Then::HalfPage(1),
        Then::HalfPage(-1),
    ];
    assert_eq!(field.then, then);
}

#[test]
fn an_expression_is_asked_for() {
    let answered = |field: &mut Field, expression: &str| {
        let (text, before) = (&field.text, &field.selections);
        let outcome = field.vim.answer(expression, text, before, &|| None);
        field.adopt(outcome);
    };
    let mut field = Field::new("|one Two two");
    field.press("/");
    assert_eq!(field.then, [Then::Ask(Question::Search)]);
    answered(&mut field, "two");
    assert_eq!(field.shown(), "one |Two two");
    field.press("n");
    assert_eq!(field.shown(), "one Two |two");
    field.press("ggd/");
    answered(&mut field, "two");
    assert_eq!(field.shown(), "|Two two", "an operator takes it as well");
    field.press("?");
    assert_eq!(field.then.last(), Some(&Then::Ask(Question::SearchBack)));
    let (text, before) = (field.text.clone(), field.selections.clone());
    field.vim.cancel(&text, &before);
    field.press("x");
    assert_eq!(field.shown(), "|wo two", "it was given up");
}

#[test]
fn what_one_does_with_the_mouse_counts() {
    let mut field = Field::new("|one two three");
    field.selections = vec![(4..7, false)];
    field.press("d");
    assert_eq!(field.shown(), "one | three");
    field.selections = vec![(0..0, false)];
    field.press("x");
    assert_eq!(field.shown(), "|ne  three");
}

#[test]
fn a_command_that_has_begun_can_be_seen() {
    let mut field = Field::new("|one two");
    field.press("d");
    assert!(field.vim.is_waiting());
    field.press("w");
    assert!(!field.vim.is_waiting());
    field.press("i");
    assert_eq!(field.vim.mode(), Mode::Insert);
    field.press("<esc>v");
    assert_eq!(field.vim.mode(), Mode::Select);
    field.press("<esc>R");
    assert_eq!(field.vim.mode(), Mode::Replace);
    field.press("<esc>:");
    assert_eq!(
        field.vim.mode(),
        Mode::Normal,
        "there are no written commands"
    );
}

#[test]
fn other_changes_are_followed() {
    let mut field = Field::new("|one two");
    field.press("dw");
    field.text = "é two\n\nthree\n".into();
    field.selections = vec![(3..3, false)];
    field.press("x");
    assert_eq!(field.shown(), "é |wo\n\nthree\n");
    field.press("G");
    assert_eq!(field.shown(), "é wo\n\nthree\n|", "the last line is empty");
}

#[test]
fn an_empty_text_can_be_edited() {
    for keys in [
        "x",
        "dd",
        "dw",
        "vd",
        "Vd",
        "J",
        "p",
        "diw",
        "G",
        "<C-v>Ia<esc>",
        "~",
        "yyp",
    ] {
        Field::new("|").press(keys);
    }
    test("|", "ione<esc>", "on|e");
    test("|one", "ddione<esc>", "on|e");
}

#[test]
fn only_what_is_different_is_replaced() {
    let two = vec![(0..0, "- ".to_owned()), (8..9, String::new())];
    assert_eq!(changes("one\nfour,\nsix", "- one\nfour\nsix"), two);
    assert_eq!(changes("one\ntwo", "one"), [(3..7, String::new())]);
    assert_eq!(changes("é", "è"), [(0..2, "è".to_owned())]);
}

#[test]
fn a_letter_of_several_characters_stays_whole() {
    test("|❤\u{fe0f}b", "x", "|b");
    test("a|👩‍🚀b", "l", "a👩‍🚀|b");
    test("a👩‍🚀|b", "h", "a|👩‍🚀b");
    test("|e\u{301}b", "rx", "|xb");
    test("a|👩‍🚀 b", "xp", "a |👩‍🚀b");
    test("❤\u{fe0f}|b", "a!<esc>", "❤\u{fe0f}b|!");
    let mut field = Field::new("|👩‍🚀 one");
    field.press("\"+yl");
    assert_eq!(field.clipboard.as_deref(), Some("👩‍🚀"));
    field.clipboard = Some("❤\u{fe0f}".into());
    field.press("\"+P");
    assert_eq!(field.text, "❤\u{fe0f}👩‍🚀 one");
}
