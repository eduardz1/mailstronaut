use super::*;

/// Apply edits the way the editor does, with `|` as the cursor.
fn edit(text: &str, change: impl Fn(&str, usize) -> Option<Edits>) -> Option<String> {
    let cursor = text.find('|').expect("cursor");
    let mut text = text.replace('|', "");
    let edits = change(&text, cursor)?;
    let cursor = moved(cursor, &edits);
    for (range, with) in edits.iter().rev() {
        text.replace_range(range.clone(), with);
    }
    text.insert(cursor, '|');
    Some(text)
}

#[test]
fn a_line_begun_with_a_dash_becomes_a_list_which_enter_goes_on_with() {
    assert_eq!(edit("Bring:\n- |", begun).as_deref(), Some("Bring:\n• |"));
    assert_eq!(edit("a - |", begun), None);
    assert_eq!(
        edit("• one|\nafter", enter).as_deref(),
        Some("• one\n• |\nafter")
    );
    assert_eq!(edit("• o|ne", enter).as_deref(), Some("• o\n• |ne"));
    assert_eq!(edit("• one\n• |", enter).as_deref(), Some("• one\n|"));
    assert_eq!(edit("|• one", enter), None);
    assert_eq!(edit("plain|", enter), None);
    assert_eq!(edit("• |one", backspace).as_deref(), Some("|one"));
    assert_eq!(edit("• o|ne", backspace), None);
}

#[test]
fn numbers_stay_in_order_around_a_new_item_and_across_levels() {
    assert_eq!(
        edit("1. a|\n    • x\n2. b\n3. c\nend", enter).as_deref(),
        Some("1. a\n2. |\n    • x\n3. b\n4. c\nend")
    );
    assert_eq!(
        edit("1. a\n2. b|", |text, at| shift(text, &(at..at), true)).as_deref(),
        Some("1. a\n    1. b|")
    );
    assert_eq!(
        edit("1. a\n    1. b|", |text, at| shift(text, &(at..at), false)).as_deref(),
        Some("1. a\n2. b|")
    );
    assert_eq!(
        edit("1. a\n    1. |", enter).as_deref(),
        Some("1. a\n2. |"),
        "an empty nested item goes one level up"
    );
    assert_eq!(
        edit("plain|", |text, at| shift(text, &(at..at), true)),
        None
    );
}

#[test]
fn selected_lines_become_a_list_and_plain_lines_again() {
    let text = "one\n\ntwo";
    let apply = |text: &str, list| {
        let mut output = text.to_owned();
        for (range, with) in toggle(text, &(0..text.len()), list).iter().rev() {
            output.replace_range(range.clone(), with);
        }
        output
    };
    let bullets = apply(text, List::Bullets);
    assert_eq!(bullets, "• one\n\n• two");
    let numbers = apply(&bullets, List::Numbers);
    assert_eq!(numbers, "1. one\n\n2. two");
    assert_eq!(apply(&numbers, List::Numbers), text);
    assert_eq!(list_at("• a\n• b", &(0..7)), Some(List::Bullets));
    assert_eq!(list_at("• a\nb", &(0..6)), None);
}

#[test]
fn marks_follow_the_text_they_were_put_on() {
    let mut styles = Styles::default();
    styles.mark(&(4..8), Mark::Bold, true);
    styles.mark(&(6..10), Mark::Italic, true);
    assert!(styles.all(&(4..8), Mark::Bold) && !styles.all(&(4..9), Mark::Bold));
    assert_eq!(styles.iter().count(), 3);
    // Typed inside bold text, and removed before it.
    styles.replaced(&(5..5), 2, styles.before(5));
    styles.replaced(&(0..3), 0, Style::default());
    assert!(styles.all(&(1..7), Mark::Bold));
    assert_eq!(styles.at(0), Style::default());
    styles.mark(&(0..20), Mark::Bold, false);
    styles.mark(&(0..20), Mark::Italic, false);
    assert!(styles.is_empty());
}

#[test]
fn an_edit_is_found_without_cutting_characters() {
    let one = |old, new, cursor| differences(old, new, &[cursor]);
    assert_eq!(one("abc", "abXc", 3), [(2..2, 1)]);
    assert_eq!(one("abc", "abXc", 0), [(2..2, 1)]);
    assert_eq!(one("ab", "abb", 2), [(1..1, 1)]);
    assert_eq!(one("é", "è", 2), [(0..2, 2)]);
    assert_eq!(one("aa", "a", 1), [(1..2, 0)]);
    assert_eq!(one("aa", "a", 0), [(0..1, 0)]);
}

#[test]
fn what_is_between_cursors_stays_as_it_is() {
    assert_eq!(
        differences("abold\nbplain", "Xabold\nXbplain", &[1, 8]),
        [(0..0, 1), (6..6, 1)]
    );
    assert_eq!(
        differences("one two", "\none\n two", &[1, 5]),
        [(0..0, 1), (3..3, 1)],
        "in one line, and with new lines"
    );
    assert_eq!(
        differences("one\ntwo", "ne\nwo", &[0, 3]),
        [(0..1, 0), (4..5, 0)]
    );
    assert_eq!(
        differences("one\ntwo\nsix", "X\ntwo\nX", &[1, 7]),
        [(0..3, 1), (8..11, 1)],
        "instead of something"
    );
    assert_eq!(
        differences("é\nbc", "x\nx", &[1, 3]),
        [(0..2, 1), (3..5, 1)],
        "of other lengths"
    );
}

#[test]
fn formatting_becomes_plain_elements_and_text_is_never_markup() {
    let text = "Hi <all>,\n• see https://a.test/x?a=1&b=2\n    1. two\n• three\nBye";
    let mut styles = Styles::default();
    styles.mark(&(0..2), Mark::Bold, true);
    styles.mark(&(0..2), Mark::Underline, true);
    assert_eq!(
        html(text, &styles, "").as_deref(),
        Some(concat!(
            "<div><b><u>Hi</u></b> &lt;all&gt;,</div>",
            "<ul><li>see <a href=\"https://a.test/x?a=1&amp;b=2\">",
            "https://a.test/x?a=1&amp;b=2</a>",
            "<ol><li>two</li></ol></li><li>three</li></ul><div>Bye</div>"
        ))
    );
    assert_eq!(html("Only words.", &Styles::default(), ""), None);
    assert_eq!(plain("• a\n    • b\n1. c"), "- a\n  - b\n1. c");
}

#[test]
fn an_answer_keeps_the_number_of_its_question() {
    assert_eq!(
        html("1. Yes\n3. No\n4. Maybe\n4. Or not", &Styles::default(), "").as_deref(),
        Some(concat!(
            "<ol><li>Yes</li><li value=\"3\">No</li><li>Maybe</li>",
            "<li value=\"4\">Or not</li></ol>"
        ))
    );
}
