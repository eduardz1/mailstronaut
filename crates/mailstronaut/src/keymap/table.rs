//! The shortcuts that are built in: for each place, its keys and what they do.

use mailstronaut_config::keymap::Mode;
use mailstronaut_modal::helix;

use super::Source;

/// Keys and the names of commands, in one place.
type Section = (&'static str, &'static [(&'static str, &'static str)]);

/// Instead of the name of a command, for keys that do nothing.
pub const NOTHING: &str = "";

/// Also in dialogs.
pub const EVERYWHERE: &str = "";
/// Anywhere in the window.
pub const WINDOW: &str = "Mailstronaut";
/// The list of mail. The folders one can move mail to are a list as well, with keys of its own.
pub const MAIL: &str = "MailRows > List";
/// The message that is open.
pub const PAGE: &str = "Mailstronaut > MailHtml";
/// The text of a message being written.
pub const BODY: &str = "MessageBody > Input";
/// There, where keys are commands.
pub const NORMAL: &str = "MessageBody && (mode == normal || mode == select) > Input";
/// There, while one selects.
pub const SELECT: &str = "MessageBody && mode == select > Input";
/// There, where keys are text.
pub const INSERT: &str = "MessageBody && mode == insert > Input";
/// There, whatever the mode does. Escape stays in the text, as one presses it without looking.
pub const ANY: &str = "MessageBody && mode > Input";
/// There, where keys are commands and nothing is selected.
pub const RESTING: &str = "MessageBody && mode == normal > Input";
/// There, unless keys are text. What is bound to nothing here goes to the mode as it is.
const QUIET: &str = "MessageBody && mode != insert > Input";

const BUILT_IN: &[Section] = &[
    (EVERYWHERE, &[("ctrl-q", "mailstronaut::QuitApplication")]),
    (
        WINDOW,
        &[
            ("ctrl-n", "mailstronaut::ComposeMessage"),
            ("ctrl-k", "mailstronaut::FocusSearch"),
            ("escape", "mailstronaut::LeaveSearch"),
            ("ctrl-r", "mailstronaut::RefreshCache"),
            ("alt-down", "mailstronaut::NextConversation"),
            ("alt-up", "mailstronaut::PreviousConversation"),
            ("alt-r", "mailstronaut::Reply"),
            ("alt-a", "mailstronaut::ReplyAll"),
            ("alt-f", "mailstronaut::Forward"),
            ("alt-e", "mailstronaut::Archive"),
            ("alt-d", "mailstronaut::Trash"),
            ("alt-j", "mailstronaut::Spam"),
            ("alt-u", "mailstronaut::ToggleRead"),
            ("alt-s", "mailstronaut::ToggleStar"),
            ("alt-t", "mailstronaut::Translate"),
            ("ctrl-1", "mailstronaut::ShowInbox"),
            ("ctrl-2", "mailstronaut::ShowDrafts"),
            ("ctrl-3", "mailstronaut::ShowReminders"),
            ("ctrl-l", "mailstronaut::FocusMessages"),
            ("ctrl-shift-t", "mailstronaut::FocusReader"),
            ("ctrl-shift-l", "mailstronaut::FocusLinks"),
            ("ctrl-,", "mailstronaut::ShowAccounts"),
            ("f1", "mailstronaut::ShowShortcuts"),
            ("ctrl-shift-d", "mailstronaut::ToggleAppearance"),
            ("ctrl-shift-r", "mailstronaut::ReloadConfiguration"),
            ("ctrl-shift-e", "mailstronaut::ExportConfiguration"),
        ],
    ),
    (
        MAIL,
        &[
            // Only where Delete cannot mean a character.
            ("delete", "mailstronaut::Trash"),
            ("ctrl-a", "mailstronaut::SelectAll"),
            // The list would only forget its selection, before anything else was asked.
            ("escape", "mailstronaut::LeaveSearch"),
        ],
    ),
    (
        PAGE,
        &[
            ("delete", "mailstronaut::Trash"),
            ("pagedown", "mailstronaut::PageDown"),
            ("pageup", "mailstronaut::PageUp"),
            ("home", "mailstronaut::DocumentHome"),
            ("end", "mailstronaut::DocumentEnd"),
            ("ctrl-c", "mailstronaut::CopySelection"),
        ],
    ),
    (
        "Composer > Input",
        &[("ctrl-enter", "mailstronaut::SendMessage")],
    ),
    (
        "Composer",
        &[("ctrl-shift-b", "mailstronaut::ToggleCopies")],
    ),
    ("Recipients", &[("tab", "mailstronaut::AcceptRecipient")]),
    (
        BODY,
        &[
            ("ctrl-b", "mailstronaut::Bold"),
            ("ctrl-i", "mailstronaut::Italic"),
            ("ctrl-u", "mailstronaut::Underline"),
            ("ctrl-shift-x", "mailstronaut::Strikethrough"),
            ("ctrl-shift-8", "mailstronaut::BulletedList"),
            ("ctrl-shift-7", "mailstronaut::NumberedList"),
            ("enter", "mailstronaut::NextItem"),
            ("backspace", "mailstronaut::LeaveItem"),
            ("tab", "mailstronaut::ItemInwards"),
            ("shift-tab", "mailstronaut::ItemOutwards"),
        ],
    ),
    // Kit has only Ctrl+Y.
    ("Input", &[("ctrl-shift-z", "input::Redo")]),
];

/// The keys of an editor, where one reads.
const MOVING: &[Section] = &[
    (
        MAIL,
        &[
            ("j", "ui::SelectDown"),
            ("k", "ui::SelectUp"),
            ("shift-j", "ui::ExtendSelectionDown"),
            ("shift-k", "ui::ExtendSelectionUp"),
            ("g g", "ui::SelectFirst"),
            ("ctrl-d", "ui::SelectPageDown"),
            ("ctrl-u", "ui::SelectPageUp"),
            ("l", "ui::Confirm"),
            ("/", "mailstronaut::FocusSearch"),
        ],
    ),
    (
        PAGE,
        &[
            ("j", "mailstronaut::LineDown"),
            ("k", "mailstronaut::LineUp"),
            ("g g", "mailstronaut::DocumentHome"),
            ("ctrl-d", "mailstronaut::PageDown"),
            ("ctrl-u", "mailstronaut::PageUp"),
            ("h", "mailstronaut::LeaveSearch"),
            ("y", "mailstronaut::CopySelection"),
            ("/", "mailstronaut::FocusSearch"),
        ],
    ),
];

const HELIX: &[Section] = &[
    (MAIL, &[("g e", "ui::SelectLast")]),
    (PAGE, &[("g e", "mailstronaut::DocumentEnd")]),
    (
        QUIET,
        &[
            ("enter", NOTHING),
            ("shift-enter", NOTHING),
            ("backspace", NOTHING),
            ("shift-backspace", NOTHING),
            ("ctrl-backspace", NOTHING),
            ("delete", NOTHING),
            ("ctrl-delete", NOTHING),
            ("tab", NOTHING),
            ("shift-tab", NOTHING),
        ],
    ),
    (ANY, &[("escape", "helix::normal_mode")]),
    (
        INSERT,
        &[
            ("ctrl-w", "input::DeleteToPreviousWordStart"),
            ("alt-d", "input::DeleteToNextWordEnd"),
            ("ctrl-u", "input::DeleteToBeginningOfLine"),
            ("ctrl-k", "input::DeleteToEndOfLine"),
            ("ctrl-h", "input::Backspace"),
            ("ctrl-d", "input::Delete"),
        ],
    ),
];

const VIM: &[Section] = &[
    (MAIL, &[("shift-g", "ui::SelectLast")]),
    (PAGE, &[("shift-g", "mailstronaut::DocumentEnd")]),
    (
        QUIET,
        &[
            ("enter", NOTHING),
            ("backspace", NOTHING),
            ("delete", NOTHING),
            ("tab", NOTHING),
            ("shift-tab", NOTHING),
            ("left", NOTHING),
            ("right", NOTHING),
            ("up", NOTHING),
            ("down", NOTHING),
            ("home", NOTHING),
            ("end", NOTHING),
            ("pageup", NOTHING),
            ("pagedown", NOTHING),
            ("ctrl-a", NOTHING),
            ("ctrl-d", NOTHING),
            ("ctrl-f", NOTHING),
            ("ctrl-h", NOTHING),
            ("ctrl-r", NOTHING),
            ("ctrl-u", NOTHING),
            ("ctrl-v", NOTHING),
            ("ctrl-w", NOTHING),
            ("ctrl-x", NOTHING),
        ],
    ),
    // Down and up as the lines are on the screen, which only the text field knows.
    (
        RESTING,
        &[("g j", "input::MoveDown"), ("g k", "input::MoveUp")],
    ),
    (
        SELECT,
        &[("g j", "ui::SelectDown"), ("g k", "ui::SelectUp")],
    ),
    (ANY, &[("escape", NOTHING), ("ctrl-[", NOTHING)]),
    (
        INSERT,
        &[
            ("ctrl-r", NOTHING),
            ("ctrl-w", "input::DeleteToPreviousWordStart"),
            ("ctrl-u", "input::DeleteToBeginningOfLine"),
            ("ctrl-h", "input::Backspace"),
        ],
    ),
];

/// Commands whose name in the file says too little, or something else than the buttons do.
pub const TITLES: &[(&str, &str)] = &[
    (
        "mailstronaut::AcceptRecipient",
        "Take the suggested recipient",
    ),
    ("mailstronaut::DocumentEnd", "Go to the end of the message"),
    (
        "mailstronaut::DocumentHome",
        "Go to the start of the message",
    ),
    ("mailstronaut::ExportConfiguration", "Export the settings"),
    ("mailstronaut::FocusLinks", "Go to the links"),
    ("mailstronaut::FocusMessages", "Go to the list of mail"),
    ("mailstronaut::FocusReader", "View as plain text"),
    ("mailstronaut::FocusSearch", "Search mail"),
    ("mailstronaut::ItemInwards", "Move the list item in"),
    ("mailstronaut::ItemOutwards", "Move the list item out"),
    ("mailstronaut::LeaveItem", "End the list"),
    ("mailstronaut::LeaveSearch", "Go back"),
    ("mailstronaut::NextItem", "Next list item"),
    ("mailstronaut::QuitApplication", "Quit"),
    ("mailstronaut::RefreshCache", "Check for mail"),
    (
        "mailstronaut::ReloadConfiguration",
        "Read the settings again",
    ),
    ("mailstronaut::SelectAll", "Select all mail in the list"),
    ("mailstronaut::ShowAccounts", "Open Settings"),
    ("mailstronaut::Spam", "Move to Junk, or out of it"),
    ("mailstronaut::ToggleAppearance", "Switch light and dark"),
    ("mailstronaut::ToggleCopies", "Show or hide Cc and Bcc"),
    ("mailstronaut::Trash", "Move to Trash"),
    ("helix::change_selection_noyank", "Change without copying"),
    ("helix::delete_selection_noyank", "Delete without copying"),
    ("helix::goto_first_nonwhitespace", "Go to the first word"),
    ("helix::rsearch", "Search backwards"),
    ("vim::Type", "Press keys of Vim"),
];

/// Whether letters are text where a shortcut works, so that it cannot have one of them.
pub fn is_typed_in(place: Option<&str>) -> bool {
    let quiet = [MAIL, PAGE, NORMAL, SELECT, RESTING, "List", "PopupMenu"];
    place.is_none_or(|place| !quiet.contains(&place))
}

/// A shortcut that is built in.
#[derive(Clone, Copy)]
pub struct Entry {
    pub place: &'static str,
    pub keys: &'static str,
    pub name: &'static str,
    pub source: Source,
}

/// All of them, those of the mode last.
pub fn all(mode: Mode) -> impl Iterator<Item = Entry> {
    let of_mode: &[&[Section]] = match mode {
        Mode::Standard => &[],
        Mode::Vim => &[MOVING, VIM],
        Mode::Helix => &[MOVING, HELIX],
    };
    let commands = if mode == Mode::Helix {
        helix::KEYS
    } else {
        &[]
    };
    let commands = commands.iter().map(|(keys, command)| Entry {
        place: NORMAL,
        keys,
        name: command.name(),
        source: Source::Mode,
    });
    let entries = |(place, keys): &Section, source| {
        let place = *place;
        let entry = move |(keys, name): &(&'static str, &'static str)| Entry {
            place,
            keys,
            name,
            source,
        };
        keys.iter().map(entry)
    };
    let built_in = BUILT_IN.iter();
    let built_in = built_in.flat_map(move |section| entries(section, Source::BuiltIn));
    let of_mode = of_mode.iter().copied().flatten();
    let of_mode = of_mode.flat_map(move |section| entries(section, Source::Mode));
    built_in.chain(of_mode).chain(commands)
}

/// What these do, they do to the open message, or to the chosen ones. A menu may be about another
/// one, so they do nothing while it is open.
pub const ABOUT_A_MESSAGE: [&str; 11] = [
    "mailstronaut::NextConversation",
    "mailstronaut::PreviousConversation",
    "mailstronaut::Reply",
    "mailstronaut::ReplyAll",
    "mailstronaut::Forward",
    "mailstronaut::ToggleRead",
    "mailstronaut::ToggleStar",
    "mailstronaut::Translate",
    "mailstronaut::Archive",
    "mailstronaut::Trash",
    "mailstronaut::Spam",
];
