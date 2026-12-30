//! Numbers as a person reads them.

/// A number with commas between its thousands, as it can be long.
pub fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let first = digits.len() % 3;
    let mut text = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && place % 3 == first {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// So many messages, in words.
pub fn messages(many: u64) -> String {
    if many == 1 {
        "1 message".into()
    } else {
        format!("{} messages", grouped(many))
    }
}

#[cfg(test)]
mod tests {
    use super::grouped;

    #[test]
    fn long_numbers_are_read_in_groups_of_three() {
        assert_eq!(
            [7, 999, 1000, 35_912, 1_234_567].map(grouped),
            ["7", "999", "1,000", "35,912", "1,234,567"]
        );
    }
}
