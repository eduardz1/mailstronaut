use gpui::{KeyContext, WindowingModes, WindowingRequest};
use mailstronaut_config::keymap::Section;

use super::*;
use rows::{list, others, rebind, reset};

/// Run this with the toolkit, but without a window or a desktop.
fn with_shortcuts(test: impl FnOnce(&mut App) + 'static) {
    let done = Rc::new(std::cell::Cell::new(false));
    let ended = done.clone();
    gpui::platform::linux(WindowingModes::HEADLESS)
        .with_windowing(WindowingRequest::Headless)
        .run(move |cx| {
            gpui::init(cx);
            init(cx);
            test(cx);
            ended.set(true);
            // Only a loop that runs can be told to end.
            cx.spawn(async move |cx| cx.update(|cx| cx.quit())).detach();
        });
    assert!(done.get());
}

fn wear(own: Keymap, cx: &mut App) -> Option<SharedString> {
    adopt("keymap.nix".into(), Ok(own), Ownership::AppOwned, cx)
}

/// What these keys do here, by name, the first one first.
fn does(keys: &str, places: &[&str], cx: &App) -> Vec<&'static str> {
    let typed: Vec<_> = keys
        .split(' ')
        .map(|key| gpui::Keystroke::parse_with_os(key, cx.platform_info().os).expect("a key"))
        .collect();
    let places: Vec<_> = places
        .iter()
        .map(|place| KeyContext::parse(place).expect("a place"))
        .collect();
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let (found, _) = keymap.bindings_for_input(&typed, &places);
    found
        .iter()
        .map(|binding| binding.action().name())
        .collect()
}

#[track_caller]
fn idle(keys: &str, places: &[&str], cx: &App) {
    assert_eq!(does(keys, places, cx), [""; 0], "{keys}");
}

const MAIL: &[&str] = &["Mailstronaut", "MailRows", "List"];
const BODY: &[&str] = &["Mailstronaut", "Composer", "MessageBody", "Input"];

#[test]
fn every_built_in_shortcut_can_be_bound() {
    with_shortcuts(|cx| {
        for mode in [Mode::Standard, Mode::Vim, Mode::Helix] {
            for table::Entry {
                place, keys, name, ..
            } in table::all(mode)
            {
                let command = (name != table::NOTHING).then(|| Command {
                    name: name.into(),
                    input: None,
                });
                let place = Some(place).filter(|place| !place.is_empty());
                let bound = binding(place, keys, command.as_ref(), cx);
                let bound = bound.unwrap_or_else(|error| panic!("{keys}: {error}"));
                let said = bound.predicate().map(|place| place.to_string());
                assert_eq!(said.as_deref(), place, "as Settings writes it");
            }
        }
        for name in table::ABOUT_A_MESSAGE {
            assert!(cx.all_action_names().contains(&name), "{name}");
        }
    });
}

#[test]
fn the_user_adds_moves_and_removes_shortcuts() {
    with_shortcuts(|cx| {
        assert_eq!(does("alt-e", MAIL, cx), ["mailstronaut::Archive"]);
        let own = include_str!("../../../../examples/keymap.nix");
        let own = mailstronaut_config::native::raw_data(own).expect("Nix");
        let own = serde_json::from_value(own).expect("a keymap");
        assert_eq!(wear(own, cx), None);
        assert_eq!(does("e", MAIL, cx), ["mailstronaut::Archive"]);
        assert_eq!(does("alt-e", MAIL, cx), ["mailstronaut::Archive"]);
        assert_eq!(does("g i", MAIL, cx), ["mailstronaut::ShowInbox"]);
        assert_eq!(does("g e", MAIL, cx), ["ui::SelectLast"], "the mode");
        idle("alt-d", MAIL, cx);
        idle("e", BODY, cx);
        assert_eq!(wear(Keymap::default(), cx), None);
        idle("e", MAIL, cx);
        assert_eq!(does("alt-d", MAIL, cx), ["mailstronaut::Trash"]);
    });
}

#[test]
fn a_key_taken_from_a_list_does_what_it_does_in_any_text() {
    with_shortcuts(|cx| {
        assert_eq!(
            does("enter", BODY, cx),
            ["mailstronaut::NextItem", "input::Enter"]
        );
        let mut own = Keymap::default();
        own.set(Some(table::BODY), "enter", None);
        wear(own.clone(), cx);
        assert_eq!(does("enter", BODY, cx), ["input::Enter"]);
        own.set(Some("Input"), "enter", None);
        wear(own, cx);
        idle("enter", BODY, cx);
    });
}

#[test]
fn a_mistake_is_named_and_the_rest_is_bound() {
    with_shortcuts(|cx| {
        for (place, keys, name, said) in [
            (
                None,
                "ctrl-j",
                "mailstronaut::Nothing",
                "there is no command \"mailstronaut::Nothing\"",
            ),
            (
                None,
                "ctrl-j-k",
                "mailstronaut::Archive",
                "\"ctrl-j-k\" are not keys",
            ),
            (
                Some("a >"),
                "ctrl-j",
                "mailstronaut::Archive",
                "\"a >\" is not a place",
            ),
        ] {
            let mut own = Keymap::default();
            let command = |name: &str| {
                Some(Command {
                    name: name.into(),
                    input: None,
                })
            };
            own.set(place, keys, command(name));
            own.set(None, "ctrl-y", command("mailstronaut::Archive"));
            let problem = wear(own, cx).expect("a problem");
            assert!(problem.contains(said), "{problem}");
            assert_eq!(does("ctrl-y", MAIL, cx), ["mailstronaut::Archive"]);
        }
        let read = adopt(
            "keymap.nix".into(),
            Err("it is empty".into()),
            Ownership::External,
            cx,
        );
        assert!(read.is_some_and(|problem| problem.contains("it is empty")));
        assert_eq!(
            does("ctrl-y", MAIL, cx),
            ["mailstronaut::Archive"],
            "the last good one stays"
        );
    });
}

#[test]
fn a_mode_has_its_keys_only_where_they_are_commands() {
    with_shortcuts(|cx| {
        let body = |mode: &'static str| ["Mailstronaut", "Composer", mode, "Input"];
        let (normal, insert) = (
            body("MessageBody mode = normal"),
            body("MessageBody mode = insert"),
        );
        let waiting = body("MessageBody mode = waiting");
        let mode = |mode| Keymap {
            mode,
            ..Keymap::default()
        };
        assert_eq!(wear(mode(Mode::Helix), cx), None);
        assert_eq!(does("w", &normal, cx), ["helix::move_next_word_start"]);
        assert_eq!(does("shift-w", &normal, cx).len(), 1);
        assert_eq!(does("g e", &normal, cx), ["helix::goto_last_line"]);
        assert_eq!(
            does("alt-d", &normal, cx)[0],
            "helix::delete_selection_noyank"
        );
        idle("enter", &normal, cx);
        idle("w", &insert, cx);
        idle("w", &waiting, cx);
        assert_eq!(does("escape", &insert, cx)[0], "helix::normal_mode");
        assert_eq!(does("escape", &waiting, cx)[0], "helix::normal_mode");
        assert_eq!(
            does("escape", &normal, cx)[0],
            "helix::normal_mode",
            "once too often leaves nothing"
        );
        assert_eq!(does("enter", &insert, cx)[0], "mailstronaut::NextItem");

        let mut own = mode(Mode::Vim);
        let twice = Command {
            name: "vim::Type".into(),
            input: Some("d d".into()),
        };
        own.set(Some(table::NORMAL), "ctrl-j", Some(twice.clone()));
        assert_eq!(wear(own, cx), None);
        assert_eq!(does("ctrl-j", &normal, cx), ["vim::Type"]);
        idle("ctrl-r", &normal, cx);
        idle("escape", &insert, cx);
        idle("escape", &normal, cx);
        assert_eq!(does("ctrl-r", MAIL, cx), ["mailstronaut::RefreshCache"]);
        let written = Command {
            input: Some("no-key".into()),
            ..twice
        };
        assert!(action(&written, cx).is_err());
        let typing = |cx: &App| {
            let rows = list(cx).into_iter();
            rows.filter(|row| row.command.name == "vim::Type").count()
        };
        assert_eq!(typing(cx), 1);
        wear(mode(Mode::Vim), cx);
        assert_eq!(typing(cx), 0, "without keys to press");
    });
}

#[test]
fn a_menu_has_none_of_the_keys_of_the_open_message() {
    with_shortcuts(|cx| {
        let menu = &["Mailstronaut", "PopupMenu"];
        idle("alt-e", menu, cx);
        assert_eq!(does("ctrl-n", menu, cx), ["mailstronaut::ComposeMessage"]);
        let mut own = Keymap::default();
        let archive = Command {
            name: "mailstronaut::Archive".into(),
            input: None,
        };
        own.set(Some(table::WINDOW), "ctrl-y", Some(archive));
        wear(own, cx);
        idle("ctrl-y", menu, cx);
    });
}

#[test]
fn a_change_in_settings_says_only_what_is_different() {
    with_shortcuts(|cx| {
        let find = |keys: &str, cx: &App| {
            let mut rows = list(cx).into_iter();
            let row = rows.find(|row| {
                row.command.name == "mailstronaut::Archive"
                    && row.binding.as_ref().map_or("", |bound| &bound.keys) == keys
            });
            row.expect("a row")
        };
        let mut own = Keymap::default();
        rebind(
            &mut own,
            &find("alt-e", cx),
            Some((Some("Mailstronaut"), "ctrl-e")),
            cx,
        );
        let window = Some("Mailstronaut".to_owned());
        assert_eq!(own.bindings.len(), 1);
        assert_eq!(own.bindings[0].context, window);
        assert_eq!(
            own.bindings[0].keys.len(),
            2,
            "the old key does nothing: {own:?}"
        );
        wear(own.clone(), cx);
        idle("alt-e", MAIL, cx);
        assert_eq!(does("ctrl-e", MAIL, cx), ["mailstronaut::Archive"]);
        assert_eq!(
            hint(
                "Archive",
                &*action(&find("ctrl-e", cx).command, cx).expect("it"),
                cx
            ),
            "Archive · Ctrl+E"
        );

        rebind(
            &mut own,
            &find("ctrl-e", cx),
            Some((Some("Mailstronaut"), "alt-e")),
            cx,
        );
        assert_eq!(
            own,
            Keymap::default(),
            "back where it was, there is nothing to say"
        );

        wear(own.clone(), cx);
        rebind(&mut own, &find("alt-e", cx), None, cx);
        wear(own.clone(), cx);
        let row = find("", cx);
        assert!(row.changed && row.place == window);
        reset(&mut own, "mailstronaut::Archive", cx);
        assert_eq!(own, Keymap::default());
    });
}

#[test]
fn a_command_gets_its_keys_back_from_another() {
    with_shortcuts(|cx| {
        let mut own = Keymap::default();
        let trash = Command {
            name: "mailstronaut::Trash".into(),
            input: None,
        };
        own.set(Some(table::WINDOW), "alt-e", Some(trash));
        wear(own.clone(), cx);
        assert_eq!(does("alt-e", MAIL, cx), ["mailstronaut::Trash"]);
        reset(&mut own, "mailstronaut::Archive", cx);
        wear(own, cx);
        assert_eq!(does("alt-e", MAIL, cx), ["mailstronaut::Archive"]);
    });
}

#[test]
fn the_last_word_on_a_key_counts() {
    with_shortcuts(|cx| {
        let section = |name: Option<&str>| Section {
            context: Some(table::WINDOW.into()),
            keys: [(
                "alt-e".to_owned(),
                name.map(|name| Command {
                    name: name.into(),
                    input: None,
                }),
            )]
            .into(),
        };
        let trash = || section(Some("mailstronaut::Trash"));
        let own = |bindings| Keymap {
            bindings,
            ..Keymap::default()
        };
        wear(own(vec![trash(), section(None)]), cx);
        idle("alt-e", MAIL, cx);
        wear(own(vec![section(None), trash()]), cx);
        assert_eq!(does("alt-e", MAIL, cx), ["mailstronaut::Trash"]);
    });
}

#[test]
fn every_title_is_of_a_command() {
    with_shortcuts(|cx| {
        for (name, _) in table::TITLES {
            assert!(names(cx).any(|known| known == *name), "{name}");
        }
        assert_eq!(rows::title("helix::goto_last_line"), "Go to last line");
    });
}

#[test]
fn a_key_spelled_in_another_way_is_the_same() {
    with_shortcuts(|cx| {
        let archive = Command {
            name: "mailstronaut::Archive".into(),
            input: None,
        };
        let mut own = Keymap {
            bindings: vec![Section {
                context: Some(table::WINDOW.into()),
                keys: [("Shift-Ctrl-E".to_owned(), Some(archive))].into(),
            }],
            ..Keymap::default()
        };
        wear(own.clone(), cx);
        let row = list(cx).into_iter().find(|row| {
            row.binding
                .as_ref()
                .is_some_and(|bound| bound.source == Source::User)
        });
        let row = row.expect("the row");
        rebind(&mut own, &row, None, cx);
        assert_eq!(own, Keymap::default());
    });
}

#[test]
fn it_says_what_else_the_keys_do() {
    with_shortcuts(|cx| {
        let rows = list(cx);
        let row = |name: &str| rows.iter().find(|row| row.title == name).expect("a row");
        assert_eq!(
            others(row("Archive"), "ctrl-n", cx),
            [("Compose message (Everywhere)".to_owned(), true)]
        );
        assert_eq!(
            others(row("Bold"), "ctrl-a", cx),
            [("Select all (Text fields)".to_owned(), false)]
        );
        assert!(others(row("Bold"), "ctrl-b", cx).is_empty(), "its own keys");
    });
}
