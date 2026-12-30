//! All commands with their shortcuts, as Settings lists them, and what a change there means for the
//! file.

use gpui::{App, KeyBinding, Keystroke, NoAction};
use mailstronaut_config::keymap::{Command, Keymap, Mode};

use super::{Shortcuts, Source, binding, same_place, table, under, written};

/// The places of Kit whose keys one meets here. It has others, for parts that are not used.
const OF_KIT: [&str; 3] = ["Input", "List", "PopupMenu"];

/// A command with one of its shortcuts, or without any.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub command: Command,
    pub title: String,
    /// What it does.
    pub about: &'static str,
    /// Where the shortcut works, as the file says it.
    pub place: Option<String>,
    pub binding: Option<Bound>,
    /// Whether the user has changed the shortcuts of this command.
    pub changed: bool,
    /// Whether it can be said in the file.
    pub sayable: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bound {
    /// The keys, as the file says them.
    pub keys: String,
    pub strokes: Vec<Keystroke>,
    pub source: Source,
}

/// A command as words: "Toggle read" for `mailstronaut::ToggleRead`.
pub fn title(name: &str) -> String {
    if let Some((_, title)) = table::TITLES.iter().find(|(known, _)| *known == name) {
        return (*title).to_owned();
    }
    let name = name.rsplit("::").next().unwrap_or(name);
    let mut title = String::with_capacity(name.len() + 4);
    for (place, letter) in name.char_indices() {
        if letter == '_' {
            title.push(' ');
        } else if place == 0 {
            title.extend(letter.to_uppercase());
        } else if letter.is_uppercase() {
            title.push(' ');
            title.extend(letter.to_lowercase());
        } else {
            title.push(letter);
        }
    }
    title
        .strip_prefix("Goto ")
        .map_or_else(|| title.clone(), |place| format!("Go to {place}"))
}

/// A place as words.
pub fn place_name(place: Option<&str>) -> String {
    match place {
        None => "Also in dialogs",
        Some(table::WINDOW) => "Everywhere",
        Some(table::MAIL) => "List of mail",
        Some(table::PAGE) => "Open message",
        Some("Composer" | "Composer > Input") => "Writing",
        Some("Recipients") => "Recipients",
        Some(table::BODY | table::ANY) => "Message text",
        Some(table::NORMAL | table::RESTING) => "Text, as commands",
        Some(table::SELECT) => "Text, selecting",
        Some(table::INSERT) => "Text, typing",
        Some("Input") => "Text fields",
        Some("List") => "Lists",
        Some("PopupMenu") => "Menus",
        Some(other) => other,
    }
    .to_owned()
}

fn place_of(binding: &KeyBinding) -> Option<String> {
    binding.predicate().map(|place| place.to_string())
}

/// All of them: ours in the order of the table, then those of the mode, then those of Kit.
pub fn list(cx: &App) -> Vec<Row> {
    let below = under(cx);
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let mut rows: Vec<Row> = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    let modes = prefix(cx.global::<Shortcuts>().own.mode);
    let ours = |name: &str| {
        name.starts_with("mailstronaut::") || modes.is_some_and(|mode| name.starts_with(mode))
    };
    let known = |binding: &&KeyBinding| {
        if binding.action().partial_eq(&NoAction) {
            return false;
        }
        Source::of(binding) != Source::Kit
            || place_of(binding).is_some_and(|place| OF_KIT.contains(&place.as_str()))
    };
    let mut commands: Vec<&KeyBinding> = below.iter().filter(known).collect();
    commands.sort_by_key(|binding| Source::of(binding) == Source::Kit);
    for binding in commands {
        let name = binding.action().name();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let mut rest: Vec<&str> = super::names(cx).collect();
    rest.sort_unstable();
    // Without keys to press, it is nothing to give a shortcut to.
    rest.retain(|name| ours(name) && *name != "vim::Type" && !names.contains(name));
    let own = cx.global::<Shortcuts>().own.bindings.iter();
    let own = own.flat_map(|section| section.keys.values().flatten());
    names.extend(rest);
    let other: Vec<&str> = own
        .map(|command| command.name.as_str())
        .filter(|name| !names.contains(name) && super::names(cx).any(|known| known == *name))
        .collect();
    names.extend(other);
    for name in names {
        let of_it = keymap
            .bindings()
            .filter(|binding| binding.action().name() == name && known(binding));
        let before = rows.len();
        for binding in of_it {
            rows.push(row(name, Some(binding), &below, cx));
        }
        if rows.len() == before {
            rows.push(row(name, None, &below, cx));
        }
    }
    rows
}

/// What the names of the commands of a mode begin with.
const fn prefix(mode: Mode) -> Option<&'static str> {
    match mode {
        Mode::Standard => None,
        Mode::Vim => Some("vim::"),
        Mode::Helix => Some("helix::"),
    }
}

fn row(name: &str, bound: Option<&KeyBinding>, below: &[KeyBinding], cx: &App) -> Row {
    let mut before = below.iter().filter(|below| below.action().name() == name);
    let changed = match bound {
        Some(bound) if Source::of(bound) == Source::User => true,
        Some(_) => false,
        None => before.clone().next().is_some(),
    };
    let input = bound.and_then(|bound| {
        let own = cx.global::<Shortcuts>().own.bindings.iter().rev();
        let mut own = own.flat_map(|section| {
            let place = section.context.as_deref();
            section
                .keys
                .iter()
                .map(move |(keys, command)| (place, keys, command))
        });
        own.find_map(|(place, keys, command)| {
            let command = command.as_ref()?;
            let own = binding(place, keys, Some(command), cx).ok()?;
            same_place(&own, bound).then(|| command.input.clone())?
        })
    });
    let command = Command {
        name: name.to_owned(),
        input,
    };
    let sayable = super::action(&command, cx)
        .is_ok_and(|action| bound.is_none_or(|bound| bound.action().partial_eq(&*action)));
    Row {
        title: title(name),
        about: super::about(name, cx),
        place: bound
            .or_else(|| before.next())
            .map_or_else(|| Some(table::WINDOW.to_owned()), place_of),
        binding: bound.map(|bound| Bound {
            keys: written(bound, cx),
            strokes: bound
                .keystrokes()
                .iter()
                .map(|key| key.inner().clone())
                .collect(),
            source: Source::of(bound),
        }),
        changed,
        sayable,
        command,
    }
}

/// Let the command of a row have other keys, perhaps in another place, or none.
pub fn rebind(own: &mut Keymap, row: &Row, to: Option<(Option<&str>, &str)>, cx: &App) {
    let place = row.place.as_deref();
    if let Some(bound) = &row.binding {
        if to == Some((place, &bound.keys)) {
            return;
        }
        clear(own, place, &bound.keys, cx);
        if bound.source != Source::User {
            own.set(place, &bound.keys, None);
        }
    }
    let Some((place, keys)) = to else { return };
    clear(own, place, keys, cx);
    let Ok(wanted) = binding(place, keys, Some(&row.command), cx) else {
        return;
    };
    let already = under(cx)
        .into_iter()
        .any(|below| same_place(&below, &wanted) && below.action().partial_eq(wanted.action()));
    if !already {
        own.set(place, keys, Some(row.command.clone()));
    }
}

/// Take back what the user changed about a command, also where another one has its keys now.
pub fn reset(own: &mut Keymap, name: &str, cx: &App) {
    let below = under(cx);
    let before = own.clone();
    for section in &before.bindings {
        let place = section.context.as_deref();
        for (keys, command) in &section.keys {
            let its = command.as_ref().is_some_and(|command| command.name == name);
            let hides = binding(place, keys, None, cx).is_ok_and(|own| {
                let mut hidden = below.iter().filter(|below| same_place(&own, below));
                hidden.any(|below| below.action().name() == name)
            });
            if its || hides {
                own.forget(place, keys);
            }
        }
    }
}

/// Forget what the file says about these keys, however it spells them.
fn clear(own: &mut Keymap, place: Option<&str>, keys: &str, cx: &App) {
    let Ok(wanted) = binding(place, keys, None, cx) else {
        return;
    };
    let before = own.clone();
    for section in &before.bindings {
        let place = section.context.as_deref();
        for keys in section.keys.keys() {
            if binding(place, keys, None, cx).is_ok_and(|own| same_place(&own, &wanted)) {
                own.forget(place, keys);
            }
        }
    }
}

/// What else these keys do, or begin to do, where the command of this row works as well, and whether
/// that loses them to it.
pub fn others(row: &Row, keys: &str, cx: &App) -> Vec<(String, bool)> {
    let place = row.place.as_deref();
    let Ok(wanted) = binding(place, keys, None, cx) else {
        return Vec::new();
    };
    let wide = |place: Option<&str>| place.is_none_or(|place| place == table::WINDOW);
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let mut found = Vec::new();
    for other in keymap.bindings() {
        let there = place_of(other);
        let there = there.as_deref();
        let begins = other
            .keystrokes()
            .iter()
            .zip(wanted.keystrokes())
            .all(|(one, other)| one == other);
        let meets = there == place || wide(there) || wide(place) || {
            let (there, here) = (there.unwrap_or_default(), place.unwrap_or_default());
            there.ends_with(here) || here.ends_with(there)
        };
        let of_kit =
            Source::of(other) == Source::Kit && !there.is_some_and(|there| OF_KIT.contains(&there));
        if begins
            && meets
            && !of_kit
            && !other.action().partial_eq(&NoAction)
            && other.action().name() != row.command.name
        {
            let text = format!("{} ({})", title(other.action().name()), place_name(there));
            let other = (text, same_place(other, &wanted));
            if !found.contains(&other) {
                found.push(other);
            }
        }
    }
    found
}
