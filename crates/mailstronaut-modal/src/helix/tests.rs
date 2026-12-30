use super::*;

/// A text field with Helix. What is selected is written as Helix writes it in its own tests:
/// `#[…|]#` for the main selection, with the cursor at the `|`, and `#(…|)#` for others.
struct Field {
    helix: Helix,
    text: String,
    selections: Selections,
    then: Vec<Then>,
    copied: Option<String>,
}

impl Field {
    fn new(text: &str) -> Self {
        let (text, selection) = helix_core::test::print(text);
        Self {
            helix: Helix::default(),
            selections: written(&helix_core::Rope::from_str(&text), &selection, Mode::Select),
            text,
            then: Vec::new(),
            copied: None,
        }
    }

    /// Press keys as in Helix, with `space`, `esc` and `ret` in angle brackets, and `A-` for Alt.
    fn press(&mut self, keys: &str) -> &mut Self {
        let mut rest = keys;
        let mut begun = String::new();
        while let Some(first) = rest.chars().next() {
            let named = rest.strip_prefix('<').and_then(|rest| rest.split_once('>'));
            let (name, after) = named.unwrap_or_else(|| rest.split_at(first.len_utf8()));
            rest = after;
            let key = name.replace("A-", "alt-").replace("C-", "ctrl-");
            if self.helix.mode() != Mode::Insert && !self.helix.is_waiting() {
                begun = format!("{begun} {key}").trim().to_owned();
                if KEYS
                    .iter()
                    .any(|(keys, _)| keys.starts_with(&format!("{begun} ")))
                {
                    continue;
                }
                let keys = std::mem::take(&mut begun);
                if let Some((_, command)) = KEYS.iter().find(|(known, _)| *known == keys) {
                    self.run(*command);
                    continue;
                }
            }
            if key == "esc" {
                self.run(Command::NormalMode);
            } else {
                self.character(match key.as_str() {
                    "ret" => '\n',
                    "space" => ' ',
                    _ => first,
                });
            }
        }
        self
    }

    fn run(&mut self, command: Command) {
        let outcome = self.helix.run(command, &self.text, &self.selections);
        self.adopt(outcome);
    }

    fn character(&mut self, character: char) {
        if self.helix.mode() != Mode::Insert {
            let outcome = self.helix.take(character, &self.text, &self.selections);
            return self.adopt(outcome);
        }
        // What the text field does by itself.
        let mut order: Vec<_> = (0..self.selections.len()).collect();
        order.sort_by_key(|place| self.selections[*place].0.start);
        let length = character.len_utf8();
        for (before, place) in order.into_iter().enumerate() {
            let at = self.selections[place].0.start + before * length;
            self.text.insert(at, character);
            self.selections[place].0 = at + length..at + length;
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
        self.copied = outcome.copied.or_else(|| self.copied.take());
    }

    fn answer(&mut self, question: Question, expression: &str) -> &mut Self {
        assert_eq!(self.then.pop(), Some(Then::Ask(question)));
        let (text, before) = (&self.text, &self.selections);
        let outcome = self.helix.answer(question, expression, text, before);
        assert!(outcome.edit.is_some(), "a match");
        self.adopt(outcome);
        self
    }

    fn shown(&self) -> String {
        let page = self.helix.page(&self.text, &self.selections);
        helix_core::test::plain(page.rope, &page.selection)
    }
}

#[track_caller]
fn test(before: &str, keys: &str, after: &str) {
    let mut field = Field::new(before);
    field.press(keys);
    assert_eq!(field.shown(), after, "{before:?} {keys}");
}

#[test]
fn words_are_selected_by_moving() {
    test("#[o|]#ne two three", "w", "#[one |]#two three");
    test("#[o|]#ne two three", "2w", "one #[two |]#three");
    test("#[o|]#ne two three", "e", "#[one|]# two three");
    test("one two #[t|]#hree", "b", "one #[|two ]#three");
    test("#[o|]#ne-two three", "W", "#[one-two |]#three");
    test("#[o|]#ne two three", "vww", "#[one two |]#three");
    test("#[o|]#ne two three", "vee", "#[one two|]# three");
}

#[test]
fn a_cursor_moves_by_what_one_sees_as_a_letter() {
    test("#[e\u{301}|]#a", "l", "e\u{301}#[a|]#");
    test("a#[👩‍🚀|]#b", "h", "#[a|]#👩‍🚀b");
    test("#[a|]#bc", "5l", "abc#[|]#");
    test("e\u{301}a#[b|]#", "Te", "e\u{301}#[|ab]#");
    test("#[a|]#be\u{301}", "te", "#[ab|]#e\u{301}");
    test("#[e\u{301}|]#a\none", "C", "#(e\u{301}|)#a\n#[o|]#ne");
}

#[test]
fn a_letter_is_found() {
    test("#[o|]#ne two three", "ft", "#[one t|]#wo three");
    test("#[o|]#ne two three", "tt", "#[one |]#two three");
    test("one two #[t|]#hree", "Fo", "one tw#[|o t]#hree");
    test("one two #[t|]#hree", "To", "one two#[| t]#hree");
    test("#[o|]#ne two three", "ft<A-.>", "one #[two t|]#hree");
    test("#[o|]#ne two three", "2ft", "#[one two t|]#hree");
    test("#[o|]#ne", "fx", "#[o|]#ne");
}

#[test]
fn lines_are_selected_whole() {
    test("o#[n|]#e\ntwo\nthree", "x", "#[one\n|]#two\nthree");
    test("o#[n|]#e\ntwo\nthree", "xx", "#[one\ntwo\n|]#three");
    test("o#[n|]#e\ntwo\nthree", "2x", "#[one\ntwo\n|]#three");
    test("o#[ne\ntw|]#o\nthree", "X", "#[one\ntwo\n|]#three");
    test("o#[ne\ntwo\nth|]#ree", "<A-x>", "one\n#[two\n|]#three");
}

#[test]
fn one_goes_to_places() {
    test("one\ntwo\nth#[r|]#ee", "gg", "#[o|]#ne\ntwo\nthree");
    test("one\ntwo\nth#[r|]#ee", "2gg", "one\n#[t|]#wo\nthree");
    test("#[o|]#ne\ntwo\nthree\n", "ge", "one\ntwo\n#[t|]#hree\n");
    test("#[o|]#ne\ntwo\nthree", "2G", "one\n#[t|]#wo\nthree");
    test("  one t#[w|]#o", "gh", "#[ |]# one two");
    test("  one t#[w|]#o", "gs", "  #[o|]#ne two");
    test("#[o|]#ne two\n", "gl", "one tw#[o|]#\n");
    test("(on#[e|]#)", "l", "(one#[)|]#");
    test("#[(|]#one (two))", "mm", "(one (two)#[)|]#");
}

#[test]
fn what_is_deleted_can_be_pasted() {
    test("#[o|]#ne two", "wdep", "two#[one |]#");
    test("#[one\n|]#two\nthree", "dp", "two\n#[one\n|]#three");
    test("#[one\n|]#two", "dp", "two\n#[one|]#");
    test("one\n#[t|]#wo", "xyP", "one\n#[two|]#two");
    test("#[one|]# two", "yp", "one#[one|]# two");
    test("#[one|]# two", "y3p", "one#[oneoneone|]# two");
    test("#[one|]# #(two|)#", "yp", "one#[one|]# two#(two|)#");
    test("#[one|]# two", "<A-d>P", "#[ |]#two");
    test("#[one|]# two", "yeR", "one#[one|]#");
}

#[test]
fn whole_lines_are_pasted_with_what_is_no_whole_line() {
    let mut field = Field::new("#(one\n|)##[two|]#");
    field.press("yp");
    assert_eq!(field.text, "one\none\ntwo\ntwo");
}

#[test]
fn a_register_keeps_its_own() {
    test("#[one|]# two", "\"ayd\"aP", "#[one|]# two");
    let mut field = Field::new("#[one|]# #(two|)#");
    field.press("<space>y");
    assert_eq!(field.copied.as_deref(), Some("one\ntwo"));
    field.helix.set_clipboard("three".into());
    assert!(field.helix.reads_clipboard(Command::PasteClipboardAfter));
    assert!(!field.helix.reads_clipboard(Command::PasteAfter));
    field.press("<space>p");
    assert_eq!(field.text, "onethree twothree");
}

#[test]
fn typing_begins_where_it_should() {
    test(
        "one #[two|]# three",
        "ivery <esc>",
        "one very #[|two]# three",
    );
    test("one #[two|]# three", "afold<esc>", "one #[twofold|]# three");
    test("one #[two|]# three", "cfour<esc>", "one four#[ |]#three");
    test("  one #[t|]#wo", "Imy <esc>", "  my #[o|]#ne two");
    test("on#[e|]#\ntwo", "A!<esc>", "one!#[\n|]#two");
    test("  on#[e|]#\ntwo", "otwo<esc>", "  one\n  two#[\n|]#two");
    test("one\nt#[w|]#o", "Oand<esc>", "one\nand#[\n|]#two");
    test(
        "one\n#[two\n|]#three",
        "cfour<esc>",
        "one\nfour#[\n|]#three",
    );
}

#[test]
fn typing_is_done_again() {
    test("#[one|]# two", "cfour<esc>w.", "four four#[|]#");
    test("#[o|]#ne\ntwo", "A!<esc>j", "one!#[\n|]#two");
    let mut field = Field::new("#[o|]#ne\ntwo\nthree");
    field.press("A!<esc>gj.gj.");
    assert_eq!(field.text, "one!\ntwo!\nthree!");
    test(
        "#[one|]# #(two|)# six",
        "a!<esc>",
        "#[one!|]# #(two!|)# six",
    );
}

#[test]
fn close_cursors_do_not_delete_the_same_twice() {
    let mut field = Field::new("abc#[d|]#ef");
    field.press("i");
    // Backspace is a key of the text field.
    (field.text, field.selections) = ("adef".into(), vec![(1..1, false)]);
    field.press("<esc>");
    (field.text, field.selections) = ("12345".into(), vec![(2..2, false), (3..3, false)]);
    field.press(".");
    assert_eq!(field.text, "45");
}

#[test]
fn selections_that_touch_stay_apart() {
    let mut field = Field::new("#[abab|]#");
    field.press("s").answer(Question::Select, "ab");
    assert_eq!(field.selections, [(0..4, false)], "the field has one");
    field.press("ms(");
    assert_eq!(field.text, "(ab)(ab)");
    let mut field = Field::new("#[three|]#");
    field.press("vs").answer(Question::Select, "e");
    field.press("a!");
    assert_eq!(field.text, "thre!e!");
    let mut field = Field::new("#[abab|]#");
    field.press("s").answer(Question::Select, "ab");
    field.text = "cdcd".into();
    field.press("rx");
    assert_eq!(field.text, "xxxx", "another text is another selection");
}

#[test]
fn there_can_be_many_cursors() {
    test("#[o|]#ne\ntwo\nsix", "2C", "#(o|)#ne\n#(t|)#wo\n#[s|]#ix");
    test("#[o|]#ne\ntwo\nsix", "Cc-<esc>", "-#(n|)#e\n-#[w|]#o\nsix");
    test("#(o|)#ne\n#[t|]#wo", ",", "one\n#[t|]#wo");
    test("#(o|)#ne\n#[t|]#wo", "<A-,>", "#[o|]#ne\ntwo");
    test("#[one\ntwo|]#", "<A-s>", "#[one|]#\n#(two|)#");
    test(
        "#[one|]# #(two|)# #(six|)#",
        ")",
        "#(one|)# #[two|]# #(six|)#",
    );
    test(
        "#[one|]# #(two|)# #(six|)#",
        "<A-)>",
        "#[six|]# #(one|)# #(two|)#",
    );
    test("#[ one |]#", "_", " #[one|]# ");
    test("a: #[1|]#\nabc: #(2|)#", "&", "a:   #[1|]#\nabc: #(2|)#");
}

#[test]
fn an_expression_is_asked_for() {
    let mut field = Field::new("#[one two one|]# one");
    field.press("s").answer(Question::Select, "one");
    assert_eq!(field.shown(), "#[one|]# two #(one|)# one");
    let mut field = Field::new("#[one, two|]#");
    field.press("S").answer(Question::Split, ", ");
    assert_eq!(field.shown(), "#[one|]#, #(two|)#");
    let mut field = Field::new("#[one|]# #(two|)#");
    field.press("K").answer(Question::Keep, "tw");
    assert_eq!(field.shown(), "one #[two|]#");
    let mut field = Field::new("#[a|]# One one ONE");
    field.press("/").answer(Question::Search, "one");
    assert_eq!(field.shown(), "a #[One|]# one ONE");
    field.press("nnn");
    assert_eq!(field.shown(), "a #[One|]# one ONE", "it begins again");
    field.press("N");
    assert_eq!(field.shown(), "a One one #[ONE|]#");
    let (text, before) = (field.text.clone(), field.selections.clone());
    let answer = field.helix.preview(Question::Search, "(", &text, &before);
    assert_eq!(answer, None, "it is no expression");
}

#[test]
fn a_selection_is_searched_for() {
    test("#[one|]# done one", "*n", "one done #[one|]#");
    test("#[one|]# done one", "<A-*>n", "one d#[one|]# one");
    test("#[a.c|]# abc a.c", "*n", "a.c abc #[a.c|]#");
}

#[test]
fn pairs_and_objects_are_known() {
    test("a (one t#[w|]#o)", "mi(", "a (#[one two|]#)");
    test("a (one t#[w|]#o)", "ma(", "a #[(one two)|]#");
    test("a \"one t#[w|]#o\"", "mi\"", "a \"#[one two|]#\"");
    test("one t#[w|]#o three", "miw", "one #[two|]# three");
    test(
        "one\n\ntw#[o|]#\nsix\n\nten",
        "mip",
        "one\n\n#[two\nsix\n|]#\nten",
    );
    test("#[one|]# two", "ms(", "#[(one)|]# two");
    test("(on#[e|]#)", "mr([", "[on#[e|]#]");
    test("(on#[e|]#)", "md(", "on#[e|]#");
    let mut field = Field::new("(one t#[w|]#o)");
    field.press("mr(");
    (field.text, field.selections) = ("x".into(), vec![(0..0, false)]);
    field.press("[");
    assert_eq!(field.text, "x", "the pair is gone meanwhile");
}

#[test]
fn text_is_changed_in_place() {
    test("#[one|]#", "rx", "#[xxx|]#");
    test("#[One|]#", "~", "#[oNE|]#");
    test("#[One|]#", "`", "#[one|]#");
    test("#[One|]#", "<A-`>", "#[ONE|]#");
    test("#[o|]#ne\n  two\nsix", "J", "#[o|]#ne two\nsix");
    test("#[one\ntwo\n\n|]#six", "J", "#[one two\n|]#six");
    test("#[o|]#ne", ">", "    #[o|]#ne");
    test("    #[o|]#ne", "<", "#[o|]#ne");
    test("\t\t#[o|]#ne", "<", "\t#[o|]#ne");
    test("#[9|]# lives", "<C-a>", "#[10|]# lives");
}

#[test]
fn what_the_field_can_do_is_left_to_it() {
    let mut field = Field::new("#[one |]#two");
    field.press("3j2k<C-d>2uU");
    let then = [
        Then::Lines(3),
        Then::Lines(-2),
        Then::HalfPage(1),
        Then::Undo(2),
        Then::Redo(1),
    ];
    assert_eq!(field.then, then);
}

#[test]
fn a_count_or_register_is_for_one_command() {
    let mut field = Field::new("#[o|]#ne two three four");
    field.press("2");
    assert_eq!(field.helix.begun(), "2");
    field.press("w");
    assert_eq!(field.helix.begun(), "");
    field.press("w");
    assert_eq!(field.shown(), "one two #[three |]#four");
    field.press("\"a");
    assert_eq!(field.helix.begun(), "\"a");
}

#[test]
fn an_empty_text_can_be_edited() {
    for keys in [
        "w", "x", "dp", "vge", "J", "C", "miw", "mm", "ms(", "yp", "ge", "]p", "%d", "&",
    ] {
        Field::new("#[|]#").press(keys);
    }
    let mut field = Field::new("#[|]#");
    field.press("ione<esc>");
    assert_eq!(field.text, "one");
}
