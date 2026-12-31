//! The commands of the Vim and Helix modes, which act on the text of a message.

use gpui::{Action, App, Keystroke};
use mailstronaut_modal::{
    helix,
    vim::{Held, Key},
};

/// What a key does to the text in one of the modes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Modal {
    /// A command of Helix.
    Helix(helix::Command),
    /// Keys for Vim, which it takes as if they were typed.
    Vim(Vec<Key>),
}

/// What `keymap.nix` calls the keys for Vim: `[ "vim::Type" "d d" ]`.
const TYPE: &str = "vim::Type";

impl Action for Modal {
    fn boxed_clone(&self) -> Box<dyn Action> {
        Box::new(self.clone())
    }

    fn partial_eq(&self, action: &dyn Action) -> bool {
        action.as_any().downcast_ref() == Some(self)
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Helix(command) => command.name(),
            Self::Vim(_) => TYPE,
        }
    }

    fn name_for_type() -> &'static str {
        "mailstronaut::Modal"
    }

    fn build(_: serde_json::Value) -> gpui::Result<Box<dyn Action>> {
        Err(std::io::Error::other("it goes by the names of its commands").into())
    }
}

/// The names of all of them.
pub fn names() -> impl Iterator<Item = &'static str> {
    let helix = helix::Command::ALL.iter().map(|command| command.name());
    helix.chain([TYPE])
}

/// What one of them does.
pub fn about(name: &str) -> Option<&'static str> {
    if name == TYPE {
        return Some("Take these keys as Vim does.");
    }
    command(name).map(helix::Command::about)
}

fn command(name: &str) -> Option<helix::Command> {
    let mut all = helix::Command::ALL.iter().copied();
    all.find(|command| command.name() == name)
}

/// The command with this name, if it is one of them.
pub fn build(name: &str, input: Option<&serde_json::Value>, cx: &App) -> Option<Modal> {
    if name != TYPE {
        return command(name).filter(|_| input.is_none()).map(Modal::Helix);
    }
    let keys = input?.as_str()?.split_whitespace().map(|key| {
        let key = Keystroke::parse_with_os(key, cx.platform_info().os).ok()?;
        vim_key(&key)
    });
    let keys: Vec<_> = keys.collect::<Option<_>>()?;
    (!keys.is_empty()).then_some(Modal::Vim(keys))
}

/// A key as Vim knows it.
pub fn vim_key(key: &Keystroke) -> Option<Key> {
    let held = Held {
        control: key.modifiers.control,
        alt: key.modifiers.alt,
        shift: key.modifiers.shift,
    };
    // One that is written in the file does not say what it types.
    let capital = held.shift.then(|| key.key.to_uppercase());
    let capital = capital.filter(|capital| *capital != key.key);
    let types = capital.as_deref().or(key.key_char.as_deref());
    Key::new(&key.key, types, held)
}
