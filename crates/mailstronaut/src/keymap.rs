//! The keyboard shortcuts: those of GPUI Kit, ours over them, and those of the user over both.

mod change;
mod modal;
pub mod pane;
mod record;
mod rows;
mod table;

pub use modal::{Modal, vim_key};

use std::{path::PathBuf, rc::Rc};

use gpui::component::kbd::Kbd;
use gpui::{
    Action, App, Global, KeyBinding, KeyBindingContextPredicate, KeyBindingMetaIndex, NoAction,
    SharedString,
};
use mailstronaut_config::{
    keymap::{Command, Keymap, Mode},
    source::Ownership,
};

/// Whose shortcut it is. GPUI lets a key that does nothing hide only what is as weak or weaker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    User,
    Mode,
    BuiltIn,
    Kit,
}

const SOURCES: [Source; 4] = [Source::User, Source::Mode, Source::BuiltIn, Source::Kit];

impl Source {
    fn index(self) -> KeyBindingMetaIndex {
        let place = SOURCES.iter().position(|source| *source == self);
        KeyBindingMetaIndex(place.and_then(|place| place.try_into().ok()).unwrap_or(0))
    }

    pub fn of(binding: &KeyBinding) -> Self {
        let index = binding.meta().map_or(0, |index| index.0);
        let place = usize::try_from(index).unwrap_or(0);
        SOURCES.get(place).copied().unwrap_or(Self::User)
    }
}

/// The shortcuts of the user, and what lies under them.
pub struct Shortcuts {
    /// Those of Kit, as it bound them.
    kit: Vec<KeyBinding>,
    pub own: Keymap,
    pub ownership: Ownership,
    pub path: Option<PathBuf>,
    /// What is wrong with the file.
    pub problem: Option<SharedString>,
}

impl Global for Shortcuts {}

/// Bind the shortcuts that are built in. Kit has to be there already.
pub fn init(cx: &mut App) {
    let keymap = cx.key_bindings();
    let mut kit: Vec<_> = keymap.borrow().bindings().cloned().collect();
    for binding in &mut kit {
        binding.set_meta(Source::Kit.index());
    }
    cx.set_global(Shortcuts {
        kit,
        own: Keymap::default(),
        ownership: Ownership::Missing,
        path: None,
        problem: None,
    });
    bind(cx);
}

/// What was read from the file. One that cannot be read changes nothing but the notice.
pub fn adopt(
    path: PathBuf,
    read: Result<Keymap, String>,
    ownership: Ownership,
    cx: &mut App,
) -> Option<SharedString> {
    let before = cx.global::<Shortcuts>();
    let known = before.problem.clone();
    let changed = read.as_ref().is_ok_and(|own| *own != before.own);
    let file = path.display();
    let problem = match read {
        Ok(own) => {
            let shortcuts = cx.global_mut::<Shortcuts>();
            (shortcuts.own, shortcuts.problem) = (own, None);
            let problem = if changed { bind(cx) } else { check(cx) };
            problem.map(|problem| {
                format!("There is a mistake in {file}: {problem}. The other shortcuts work.")
            })
        }
        Err(error) => Some(format!(
            "{file} cannot be used: {error}. The shortcuts stay as they were."
        )),
    };
    let problem = problem.map(SharedString::from);
    let shortcuts = cx.global_mut::<Shortcuts>();
    (shortcuts.path, shortcuts.ownership) = (Some(path), ownership);
    shortcuts.problem.clone_from(&problem);
    problem.filter(|problem| known.as_ref() != Some(problem))
}

/// Whether Settings may change the shortcuts.
fn is_ours(cx: &App) -> bool {
    let ownership = cx.global::<Shortcuts>().ownership;
    matches!(ownership, Ownership::AppOwned | Ownership::Missing)
}

pub fn mode(cx: &App) -> Mode {
    cx.global::<Shortcuts>().own.mode
}

/// Put all shortcuts in force. Whatever cannot be bound is left out, and the first of it named.
fn bind(cx: &mut App) -> Option<String> {
    let (own, problem) = own_bindings(cx);
    let mut bindings = under(cx);
    // Where the user says what a key does, nothing is left of what it did there.
    let replaced =
        bindings.extract_if(.., |binding| own.iter().any(|own| same_place(own, binding)));
    let replaced: Vec<_> = replaced.collect();
    let mut last: Vec<KeyBinding> = Vec::with_capacity(own.len());
    for binding in own {
        last.retain(|earlier| !same_place(earlier, &binding));
        last.push(binding);
    }
    bindings.extend(last.into_iter().filter(|own| {
        // It has already done nothing here. One that stayed would hide what is less special.
        !own.action().partial_eq(&NoAction) || !replaced.iter().any(|gone| same_place(own, gone))
    }));
    let quiet = quiet_in_menus(&bindings, cx);
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
    cx.bind_keys(quiet);
    problem
}

/// What is wrong with the shortcuts that are in force already.
fn check(cx: &App) -> Option<String> {
    own_bindings(cx).1
}

/// Whether both are the same keys in the same place.
pub fn same_place(one: &KeyBinding, other: &KeyBinding) -> bool {
    one.keystrokes() == other.keystrokes() && one.predicate() == other.predicate()
}

/// Everything but the user's own.
pub fn under(cx: &App) -> Vec<KeyBinding> {
    let shortcuts = cx.global::<Shortcuts>();
    let mode = shortcuts.own.mode;
    let mut bindings = shortcuts.kit.clone();
    for entry in table::all(mode) {
        let place = Some(entry.place).filter(|place| *place != table::EVERYWHERE);
        let command = (entry.name != table::NOTHING).then(|| Command {
            name: entry.name.to_owned(),
            input: None,
        });
        // A test sees to it that each of them can be bound.
        if let Ok(binding) = binding(place, entry.keys, command.as_ref(), cx) {
            bindings.push(binding.with_meta(entry.source.index()));
        }
    }
    bindings
}

fn own_bindings(cx: &App) -> (Vec<KeyBinding>, Option<String>) {
    let mut problem = None;
    let mut bindings = Vec::new();
    for section in &cx.global::<Shortcuts>().own.bindings {
        for (keys, command) in &section.keys {
            match binding(section.context.as_deref(), keys, command.as_ref(), cx) {
                Ok(binding) => bindings.push(binding.with_meta(Source::User.index())),
                Err(error) => _ = problem.get_or_insert(error),
            }
        }
    }
    (bindings, problem)
}

/// A shortcut as it is written in the file.
pub fn binding(
    context: Option<&str>,
    keys: &str,
    command: Option<&Command>,
    cx: &App,
) -> Result<KeyBinding, String> {
    let place = context
        .map(KeyBindingContextPredicate::parse)
        .transpose()
        .map_err(|_| format!("\"{}\" is not a place", context.unwrap_or_default()))?;
    let action = command.map_or_else(
        || Ok(Box::new(NoAction) as Box<dyn Action>),
        |command| action(command, cx),
    )?;
    if keys.trim().is_empty() {
        return Err("a shortcut has no keys".into());
    }
    KeyBinding::load(keys, action, place.map(Rc::new), false, None, cx)
        .map_err(|_| format!("\"{keys}\" are not keys like \"ctrl-shift-a\" or \"g i\""))
}

/// The names of all commands.
pub fn names(cx: &App) -> impl Iterator<Item = &'static str> {
    cx.all_action_names().iter().copied().chain(modal::names())
}

/// What the command with this name does.
pub fn about(name: &str, cx: &App) -> &'static str {
    let documented = || cx.action_documentation().get(name).copied();
    modal::about(name).or_else(documented).unwrap_or_default()
}

/// The command with this name.
pub fn action(command: &Command, cx: &App) -> Result<Box<dyn Action>, String> {
    let name = &command.name;
    if let Some(action) = modal::build(name, command.input.as_ref(), cx) {
        return Ok(Box::new(action));
    }
    if !names(cx).any(|known| known == name) {
        return Err(format!("there is no command \"{name}\""));
    }
    if let Ok(action) = cx.build_action(name, command.input.clone()) {
        return Ok(action);
    }
    // Kit has some that cannot be made from their name, but it has bound them.
    let kit = &cx.global::<Shortcuts>().kit;
    let bound = kit.iter().find(|binding| binding.action().name() == name);
    bound
        .filter(|_| command.input.is_none())
        .map(|binding| binding.action().boxed_clone())
        .ok_or_else(|| format!("the command \"{name}\" needs more than its name"))
}

/// The open message is not what a menu is about, so its keys do nothing while one is open.
fn quiet_in_menus(bindings: &[KeyBinding], cx: &App) -> Vec<KeyBinding> {
    let about = bindings.iter().filter(|binding| {
        let place = binding.predicate().map(|place| place.to_string());
        place.is_none_or(|place| place == table::WINDOW)
            && table::ABOUT_A_MESSAGE.contains(&binding.action().name())
    });
    about
        .filter_map(|about| binding(Some("PopupMenu"), &written(about, cx), None, cx).ok())
        .collect()
}

/// The keys as one writes them in the file.
pub fn written(binding: &KeyBinding, cx: &App) -> String {
    let os = cx.platform_info().os;
    let keys = binding.keystrokes().iter();
    keys.map(|key| key.unparse(os))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The keys as they are on the keyboard.
pub fn shown(binding: &KeyBinding) -> String {
    let keys = binding.keystrokes().iter();
    keys.map(|key| Kbd::format(key.inner()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The keys of a command, those that work in the whole window before others.
pub fn keys(action: &dyn Action, cx: &App) -> Option<String> {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let mut bindings: Vec<_> = keymap.bindings_for_action(action).collect();
    bindings.sort_by_key(|binding| {
        let place = binding.predicate();
        place.is_some_and(|place| place.to_string() != table::WINDOW)
    });
    bindings.first().map(|binding| shown(binding))
}

/// The name of a button with the keys that do the same, for its tooltip.
pub fn hint(name: &str, action: &dyn Action, cx: &App) -> SharedString {
    keys(action, cx).map_or_else(
        || name.to_owned().into(),
        |keys| format!("{name} · {keys}").into(),
    )
}

#[cfg(test)]
mod tests;
