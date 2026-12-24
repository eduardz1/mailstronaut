//! Theme files: colours of one's own, each in a Nix file in the folder `themes` beside the
//! configuration. A file says only what is to be different.

use std::path::Path;

use serde::{Deserialize, Deserializer, de::Error as _};
use tokio_util::sync::CancellationToken;

use crate::{process, source};

/// A solid colour, written as `"#8ba4b0"`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Color(pub u32);

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.strip_prefix('#')
            .filter(|digits| digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|digits| u32::from_str_radix(digits, 16).ok())
            .map(Self)
            .ok_or_else(|| D::Error::custom(format!("\"{text}\" is not a colour like \"#8ba4b0\"")))
    }
}

/// The colours of a theme. What is absent from a file follows from the others, or stays as it is
/// built in.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Colors {
    /// Around the mail: the folders and the bars.
    pub window: Option<Color>,
    /// The list and the messages.
    pub page: Option<Color>,
    /// Fields and notes on a page, and the light at the top of the window.
    pub raised: Option<Color>,
    /// Menus, dialogs and notices.
    pub menu: Option<Color>,
    /// Below the pointer.
    pub hover: Option<Color>,
    /// Lines between things.
    pub border: Option<Color>,
    /// What is read first.
    pub text: Option<Color>,
    /// What goes with it, such as times.
    pub secondary_text: Option<Color>,
    /// What is chosen.
    pub accent: Option<Color>,
    /// Stars and reminders.
    pub warning: Option<Color>,

    /// The palette, from which everything below is taken unless it is set. Also errors.
    pub red: Option<Color>,
    /// Part of the palette.
    pub yellow: Option<Color>,
    /// What went well.
    pub green: Option<Color>,
    /// Part of the palette.
    pub cyan: Option<Color>,
    /// Part of the palette.
    pub blue: Option<Color>,
    /// Part of the palette.
    pub violet: Option<Color>,

    /// The one button that matters most.
    pub button: Option<Color>,
    /// The dot at unread mail.
    pub unread: Option<Color>,
    /// A deadline today.
    pub due_soon: Option<Color>,
    /// A deadline far away.
    pub due_later: Option<Color>,
    /// The accounts, in the order of the configuration.
    pub accounts: Option<Vec<Color>>,
    /// Behind the initials of people.
    pub initials: Option<Vec<Color>>,
}

/// Read the theme with this name.
///
/// # Errors
/// Says what is wrong with the file, for the user to read.
pub async fn load(
    folder: &Path,
    name: &str,
    executable: &Path,
    cancellation: &CancellationToken,
) -> Result<Colors, String> {
    let path = folder.join(format!("{name}.nix"));
    let text = tokio::task::spawn_blocking(move || source::read(&path))
        .await
        .map_err(|_| "it could not be read".to_owned())?
        .map_err(|_| "it must be a readable file of moderate size".to_owned())?
        .ok_or_else(|| format!("there is no file themes/{name}.nix"))?;
    let value = process::evaluate_raw(executable, &text, cancellation)
        .await
        .map_err(|_| "it is not valid Nix, or not plain data".to_owned())?;
    colors(value)
}

fn colors(value: serde_json::Value) -> Result<Colors, String> {
    let colors: Colors = serde_json::from_value(value).map_err(|error| error.to_string())?;
    if [&colors.accounts, &colors.initials]
        .into_iter()
        .flatten()
        .any(Vec::is_empty)
    {
        return Err("a list of colours is empty".into());
    }
    Ok(colors)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Colors, String> {
        colors(crate::native::raw_data(text).expect("Nix"))
    }

    #[test]
    fn the_example_is_a_theme_with_every_colour() {
        let text = include_str!("../../../examples/theme.nix");
        let Colors {
            window: Some(_),
            page: Some(page),
            raised: Some(_),
            menu: Some(_),
            hover: Some(_),
            border: Some(_),
            text: Some(_),
            secondary_text: Some(_),
            accent: Some(_),
            warning: Some(_),
            red: Some(_),
            yellow: Some(_),
            green: Some(_),
            cyan: Some(_),
            blue: Some(_),
            violet: Some(_),
            button: Some(_),
            unread: Some(_),
            due_soon: Some(_),
            due_later: Some(_),
            accounts: Some(_),
            initials: Some(_),
        } = read(text).expect("a theme")
        else {
            panic!("a colour is missing");
        };
        assert_eq!(page, Color(0x0018_1616));
    }

    #[test]
    fn what_is_wrong_is_named() {
        for (text, said) in [
            ("{ page = \"white\"; }", "\"white\" is not a colour"),
            ("{ page = \"#fff\"; }", "\"#fff\" is not a colour"),
            (
                "{ background = \"#ffffff\"; }",
                "unknown field `background`",
            ),
            ("{ accounts = [ ]; }", "a list of colours is empty"),
        ] {
            let error = read(text).expect_err("refused");
            assert!(error.contains(said), "{error}");
        }
        assert!(read("{ }").is_ok(), "nothing has to be set");
    }
}
