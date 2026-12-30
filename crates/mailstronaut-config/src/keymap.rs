//! The keyboard shortcuts of one's own: the file `keymap.nix` beside the configuration. It has only
//! what is to be different from the built-in ones.

use std::{collections::BTreeMap, fmt::Write as _, path::Path};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::{
    helper, native,
    persistence::Error,
    process,
    source::{self, Ownership, WriteMode},
};

/// The name of the file.
pub const FILE: &str = "keymap.nix";

const ABOUT: &str = "# Settings writes this file, without comments of yours. To keep it for yourself, remove the line above.\n";

/// What `keymap.nix` says.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct Keymap {
    /// How text is edited, and which keys move through mail besides the arrows.
    pub mode: Mode,
    /// Shortcuts, by where they work. A later one goes before an earlier one.
    pub bindings: Vec<Section>,
}

/// The keys of an editor.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Those of any text field.
    #[default]
    Standard,
    /// Those of Vim.
    Vim,
    /// Those of Helix.
    Helix,
}

/// The shortcuts of one place.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    /// Where they work, such as `MailRows > List`. Everywhere, if absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// What each key does. Nothing, for `null`.
    pub keys: BTreeMap<String, Option<Command>>,
}

/// Something a key can do: `"mailstronaut::Archive"`, or `[ "name" { … } ]` for one that needs more.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Command {
    /// What it is called.
    pub name: String,
    /// What else it is told.
    pub input: Option<Value>,
}

/// What is said of a key that is set to something else.
const COMMAND: &str =
    "a key needs the name of a command, or a list of its name and what it is told, or null";

impl<'de> Deserialize<'de> for Command {
    fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Written {
            Name(String),
            Told(String, Value),
        }
        match Written::deserialize(source) {
            Ok(Written::Name(name)) => Ok(Self { name, input: None }),
            Ok(Written::Told(name, input)) => Ok(Self {
                name,
                input: Some(input),
            }),
            Err(_) => Err(D::Error::custom(COMMAND)),
        }
    }
}

impl Serialize for Command {
    fn serialize<S: Serializer>(&self, target: S) -> Result<S::Ok, S::Error> {
        match &self.input {
            None => self.name.serialize(target),
            Some(input) => (&self.name, input).serialize(target),
        }
    }
}

impl Keymap {
    /// What this key is set to in this place.
    #[must_use]
    pub fn get(&self, context: Option<&str>, keys: &str) -> Option<&Option<Command>> {
        let mut sections = self.bindings.iter().rev();
        sections.find_map(|section| {
            let here = section.context.as_deref() == context;
            here.then(|| section.keys.get(keys)).flatten()
        })
    }

    /// Let a key do something in a place, or nothing.
    pub fn set(&mut self, context: Option<&str>, keys: &str, command: Option<Command>) {
        self.forget(context, keys);
        let last = self.bindings.iter_mut().rev();
        let mut same = last.filter(|section| section.context.as_deref() == context);
        if let Some(section) = same.next() {
            section.keys.insert(keys.to_owned(), command);
        } else {
            self.bindings.push(Section {
                context: context.map(str::to_owned),
                keys: BTreeMap::from([(keys.to_owned(), command)]),
            });
        }
    }

    /// Leave a key to the built-in shortcuts again.
    pub fn forget(&mut self, context: Option<&str>, keys: &str) {
        for section in &mut self.bindings {
            if section.context.as_deref() == context {
                section.keys.remove(keys);
            }
        }
        self.bindings.retain(|section| !section.keys.is_empty());
    }

    /// As Nix, for the file or for Home Manager, with a line for each key.
    /// # Errors
    /// Rejects more than fits into a file.
    pub fn to_nix(&self) -> Result<String, native::Error> {
        let mode = value(&self.mode)?;
        let mut text = format!("{{\n  mode = {mode};\n  bindings = [\n");
        for section in &self.bindings {
            text.push_str("    {\n");
            if let Some(context) = &section.context {
                _ = writeln!(text, "      context = {};", value(context)?);
            }
            text.push_str("      keys = {\n");
            for (keys, command) in &section.keys {
                let (keys, command) = (value(keys)?, value(command)?);
                _ = writeln!(text, "        {keys} = {command};");
            }
            text.push_str("      };\n    }\n");
        }
        text.push_str("  ];\n}\n");
        if text.len() > crate::MAX_SOURCE_BYTES {
            return Err(native::Error);
        }
        Ok(text)
    }
}

fn value(value: &impl Serialize) -> Result<String, native::Error> {
    snix_serde::to_string(value).map_err(|_| native::Error)
}

/// Read the shortcuts, and whose file they are in. Without a file there are none.
///
/// # Errors
/// Says what is wrong with the file, for the user to read.
pub async fn load(
    path: &Path,
    executable: &Path,
    cancel: &CancellationToken,
) -> (Result<Keymap, String>, Ownership) {
    let read = tokio::task::spawn_blocking({
        let path = path.to_owned();
        move || {
            let text = source::read(&path)?;
            Ok::<_, source::Error>((text, source::ownership(&path)?))
        }
    });
    let (text, ownership) = match read.await {
        Ok(Ok((Some(text), ownership))) => (text, ownership),
        Ok(Ok((None, ownership))) => return (Ok(Keymap::default()), ownership),
        _ => {
            let problem = "it cannot be read, or is larger than 256 KiB".to_owned();
            return (Err(problem), Ownership::Unavailable);
        }
    };
    let keymap = evaluate(&text, executable, cancel).await;
    let keymap = keymap.map_err(|error| match error {
        process::EvaluationError::Rejected(reason) => reason,
        error => error.to_string(),
    });
    (keymap, ownership)
}

async fn evaluate(
    text: &str,
    executable: &Path,
    cancel: &CancellationToken,
) -> Result<Keymap, process::EvaluationError> {
    let value = process::evaluate_raw(executable, text, cancel).await?;
    fitted(value).map_err(process::EvaluationError::Rejected)
}

fn fitted(value: Value) -> Result<Keymap, String> {
    serde_json::from_value(value).map_err(|error| {
        let error = error.to_string();
        if error.contains(COMMAND) {
            COMMAND.into()
        } else {
            helper::misfit(&error)
        }
    })
}

/// Write the shortcuts to the file, which begins with the first change.
///
/// # Errors
/// Refuses a file that is not ours to write, cannot be read, or no longer says what is `expected`.
pub async fn save(
    path: &Path,
    executable: &Path,
    expected: &Keymap,
    keymap: &Keymap,
    cancel: &CancellationToken,
) -> Result<(), Error> {
    let edit = source::Edit::begin(path).map_err(Error::Source)?;
    let (current, mode) = match edit.current() {
        None => (Keymap::default(), WriteMode::Initialize),
        Some(text) => (
            evaluate(text, executable, cancel)
                .await
                .map_err(Error::Evaluation)?,
            WriteMode::Application,
        ),
    };
    if current != *expected {
        return Err(Error::Changed);
    }
    let text = keymap.to_nix().map_err(Error::Serialization)?;
    tokio::task::spawn_blocking(move || edit.commit(&format!("{ABOUT}{text}"), mode))
        .await
        .map_err(|_| Error::Task)?
        .map_err(Error::Source)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Keymap, String> {
        native::raw_data(text).and_then(fitted)
    }

    fn command(name: &str) -> Command {
        Command {
            name: name.into(),
            input: None,
        }
    }

    #[test]
    fn the_example_says_what_keys_do() {
        let keymap = read(include_str!("../../../examples/keymap.nix")).expect("a keymap");
        assert_eq!(keymap.mode, Mode::Helix);
        assert_eq!(
            keymap.get(Some("MailRows > List"), "e"),
            Some(&Some(command("mailstronaut::Archive")))
        );
        assert_eq!(keymap.get(Some("Mailstronaut"), "alt-d"), Some(&None));
        assert_eq!(keymap.get(None, "alt-d"), None);
    }

    #[test]
    fn what_is_written_is_read_again() {
        let mut keymap = Keymap {
            mode: Mode::Vim,
            ..Keymap::default()
        };
        keymap.set(None, "ctrl-q", None);
        keymap.set(Some("List"), "g g", Some(command("ui::SelectFirst")));
        let told = Command {
            name: "vim::Type".into(),
            input: Some(Value::from("d d")),
        };
        keymap.set(Some("List"), "\"", Some(told));
        let text = keymap.to_nix().expect("Nix");
        assert!(text.contains("\n        \"ctrl-q\" = null;\n"), "{text}");
        assert_eq!(read(&text), Ok(keymap));
    }

    #[test]
    fn a_key_is_set_once_and_can_be_forgotten() {
        let mut keymap = Keymap::default();
        keymap.set(Some("List"), "j", Some(command("a::B")));
        keymap.set(None, "j", Some(command("a::C")));
        keymap.set(Some("List"), "j", Some(command("a::D")));
        assert_eq!(keymap.bindings.len(), 2);
        assert_eq!(keymap.get(Some("List"), "j"), Some(&Some(command("a::D"))));
        keymap.forget(Some("List"), "j");
        keymap.forget(None, "j");
        assert_eq!(keymap, Keymap::default(), "nothing is left behind");
    }

    #[test]
    fn what_is_wrong_is_named() {
        for (text, said) in [
            (
                "{ mode = \"emacs\"; }",
                "a value other than one of `standard`, `vim`, `helix`",
            ),
            ("{ keys = { }; }", "there is no setting called keys"),
            ("# mine\n{\n  mode = ;\n}", "a mistake on line 3"),
            ("{\n  mode = \"vim\"\n}\n", "a mistake on line 3"),
            ("{\n  mode = vim;\n}", "a mistake on line 2"),
            (
                "{ bindings = [ { keys = { a = 1; }; } ]; }",
                "a key needs the name of a command",
            ),
        ] {
            let error = read(text).expect_err("refused");
            assert!(error.contains(said), "{error}");
        }
    }
}
