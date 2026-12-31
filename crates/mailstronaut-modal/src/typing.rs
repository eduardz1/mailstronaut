//! What was typed. The text field takes text by itself, so this is found by comparing.

/// What typing did at a cursor, in characters.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Typed {
    /// What it deleted before the place where it began.
    pub before: usize,
    /// What it deleted after that place.
    pub after: usize,
    pub text: String,
}

/// What made `new` of `old`. It began at these places, the first one first, and the first cursor is
/// now where `end` says. All other cursors got the same.
pub fn typed(old: &str, new: &str, places: &[usize], end: usize) -> Option<Typed> {
    let place = *places.first()?;
    let (before, rest) = old.split_at_checked(place)?;
    let same = before.char_indices().zip(new.chars());
    let start = same.take_while(|((_, old), new)| old == new);
    let start = start
        .last()
        .map_or(0, |((at, letter), _)| at + letter.len_utf8());
    let (end, after) = if places.len() == 1 {
        let behind = rest
            .char_indices()
            .rev()
            .zip(new.get(start..)?.chars().rev());
        let same = behind.take_while(|((_, old), new)| old == new).last();
        let same = same.map_or(0, |((at, _), _)| rest.len() - at);
        (new.len() - same, rest.len() - same)
    } else {
        (end, 0)
    };
    Some(Typed {
        before: before.get(start..)?.chars().count(),
        after: rest.get(..after)?.chars().count(),
        text: new.get(start..end)?.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test(old: &str, new: &str, (before, text, after): (usize, &str, usize)) {
        let place = old.find('|').expect("a place");
        let end = new.find('|').expect("an end");
        let (old, new) = (old.replacen('|', "", 1), new.replacen('|', "", 1));
        let text = text.to_owned();
        let expected = Typed {
            before,
            after,
            text,
        };
        assert_eq!(
            typed(&old, &new, &[place], end),
            Some(expected),
            "{old} {new}"
        );
    }

    #[test]
    fn what_was_typed_is_found() {
        test("one | two", "one more | two", (0, "more ", 0));
        test("aa|a", "aaaa|a", (0, "aa", 0));
        test("one| two", "ox| two", (2, "x", 0));
        test("one |two", "one |o", (0, "", 2));
        test("|", "é|", (0, "é", 0));
        test("one|", "one|", (0, "", 0));
    }

    #[test]
    fn the_first_of_many_cursors_tells_for_all() {
        let typed = typed("one\ntwo", "one!\ntwo!", &[3, 7], 4);
        let text = "!".to_owned();
        assert_eq!(
            typed,
            Some(Typed {
                before: 0,
                after: 0,
                text
            })
        );
    }
}
