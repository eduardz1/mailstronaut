//! The commands of Helix, with the names Helix has for them.

macro_rules! commands {
    ($($(#[doc = $about:literal])+ $command:ident = $name:literal,)+) => {
        /// Something a key does outside of typing.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Command {
            $($(#[doc = $about])+ $command,)+
        }

        impl Command {
            /// All of them.
            pub const ALL: &[Self] = &[$(Self::$command,)+];

            /// What it is called in `keymap.nix`.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$command => concat!("helix::", $name),)+
                }
            }

            /// What it does.
            #[must_use]
            pub const fn about(self) -> &'static str {
                match self {
                    $(Self::$command => concat!($($about),+).trim_ascii_start(),)+
                }
            }
        }
    };
}

commands! {
    /// Stop typing, or selecting.
    NormalMode = "normal_mode",
    /// Have all that moves extend the selection, or not any more.
    SelectMode = "select_mode",
    /// Type before the selection.
    InsertMode = "insert_mode",
    /// Type after the selection.
    AppendMode = "append_mode",
    /// Type at the start of the line.
    InsertAtLineStart = "insert_at_line_start",
    /// Type at the end of the line.
    InsertAtLineEnd = "insert_at_line_end",
    /// Type in a new line below.
    OpenBelow = "open_below",
    /// Type in a new line above.
    OpenAbove = "open_above",
    /// Type the same as the last time, here.
    RepeatLastInsert = "repeat_last_insert",

    /// Move left.
    MoveCharLeft = "move_char_left",
    /// Move right.
    MoveCharRight = "move_char_right",
    /// Move down a line, as it is on the screen.
    MoveVisualLineDown = "move_visual_line_down",
    /// Move up a line, as it is on the screen.
    MoveVisualLineUp = "move_visual_line_up",
    /// Move down a line of the text.
    MoveLineDown = "move_line_down",
    /// Move up a line of the text.
    MoveLineUp = "move_line_up",
    /// Move down by half of what is in sight.
    PageCursorHalfDown = "page_cursor_half_down",
    /// Move up by half of what is in sight.
    PageCursorHalfUp = "page_cursor_half_up",
    /// Move to the start of the next word.
    MoveNextWordStart = "move_next_word_start",
    /// Move to the start of the word before.
    MovePrevWordStart = "move_prev_word_start",
    /// Move to the end of the next word.
    MoveNextWordEnd = "move_next_word_end",
    /// Move to what follows the next space.
    MoveNextLongWordStart = "move_next_long_word_start",
    /// Move back to what follows a space.
    MovePrevLongWordStart = "move_prev_long_word_start",
    /// Move to before the next space.
    MoveNextLongWordEnd = "move_next_long_word_end",
    /// Select to the next of a character, with it.
    FindNextChar = "find_next_char",
    /// Select to the next of a character, without it.
    FindTillChar = "find_till_char",
    /// Select back to a character, with it.
    FindPrevChar = "find_prev_char",
    /// Select back to a character, without it.
    TillPrevChar = "till_prev_char",
    /// Look for the same character again, or take the same text object.
    RepeatLastMotion = "repeat_last_motion",
    /// Go to the start of the text, or to the line whose number was typed.
    GotoFileStart = "goto_file_start",
    /// Go to the last line.
    GotoLastLine = "goto_last_line",
    /// Go to the line whose number was typed, or to the last one.
    GotoLine = "goto_line",
    /// Go to the column whose number was typed.
    GotoColumn = "goto_column",
    /// Go to the start of the line.
    GotoLineStart = "goto_line_start",
    /// Go to the end of the line.
    GotoLineEnd = "goto_line_end",
    /// Go to the first word of the line.
    GotoFirstNonwhitespace = "goto_first_nonwhitespace",
    /// Go to the next paragraph.
    GotoNextParagraph = "goto_next_paragraph",
    /// Go to the paragraph before.
    GotoPrevParagraph = "goto_prev_paragraph",
    /// Go to the other one of a pair of brackets.
    MatchBrackets = "match_brackets",

    /// Search as you type. A regular expression is understood.
    Search = "search",
    /// Search backwards as you type.
    Rsearch = "rsearch",
    /// Go to the next match.
    SearchNext = "search_next",
    /// Go to the match before.
    SearchPrev = "search_prev",
    /// Search for what is selected, as whole words.
    SearchSelectionDetectWordBoundaries = "search_selection_detect_word_boundaries",
    /// Search for what is selected.
    SearchSelection = "search_selection",

    /// Select all of the text.
    SelectAll = "select_all",
    /// Select the line, then the next one as well.
    ExtendLineBelow = "extend_line_below",
    /// Select the lines whole.
    ExtendToLineBounds = "extend_to_line_bounds",
    /// Leave lines out that are not selected whole.
    ShrinkToLineBounds = "shrink_to_line_bounds",
    /// Select inside of a word, paragraph or pair.
    SelectTextobjectInner = "select_textobject_inner",
    /// Select a word, paragraph or pair with what is around it.
    SelectTextobjectAround = "select_textobject_around",
    /// Select every match within the selection.
    SelectRegex = "select_regex",
    /// Split the selection where something matches.
    SplitSelection = "split_selection",
    /// Split the selection into its lines.
    SplitSelectionOnNewline = "split_selection_on_newline",
    /// Make all selections one.
    MergeSelections = "merge_selections",
    /// Join selections that touch each other.
    MergeConsecutiveSelections = "merge_consecutive_selections",
    /// Keep only selections in which something matches.
    KeepSelections = "keep_selections",
    /// Drop selections in which something matches.
    RemoveSelections = "remove_selections",
    /// Keep only the main selection.
    KeepPrimarySelection = "keep_primary_selection",
    /// Drop the main selection.
    RemovePrimarySelection = "remove_primary_selection",
    /// Select the same on the next line as well.
    CopySelectionOnNextLine = "copy_selection_on_next_line",
    /// Select the same on the line before as well.
    CopySelectionOnPrevLine = "copy_selection_on_prev_line",
    /// Select only the cursor.
    CollapseSelection = "collapse_selection",
    /// Have the cursor at the other end of the selection.
    FlipSelections = "flip_selections",
    /// Have the cursor at the end of the selection.
    EnsureSelectionsForward = "ensure_selections_forward",
    /// Leave spaces at the ends out of the selection.
    TrimSelections = "trim_selections",
    /// Make the next selection the main one.
    RotateSelectionsForward = "rotate_selections_forward",
    /// Make the selection before the main one.
    RotateSelectionsBackward = "rotate_selections_backward",
    /// Pass what is selected on to the next selection.
    RotateSelectionContentsForward = "rotate_selection_contents_forward",
    /// Pass what is selected back to the selection before.
    RotateSelectionContentsBackward = "rotate_selection_contents_backward",

    /// Delete, and keep it for pasting.
    DeleteSelection = "delete_selection",
    /// Delete.
    DeleteSelectionNoyank = "delete_selection_noyank",
    /// Replace by typing, and keep what was there for pasting.
    ChangeSelection = "change_selection",
    /// Replace by typing.
    ChangeSelectionNoyank = "change_selection_noyank",
    /// Copy, for pasting here.
    Yank = "yank",
    /// Paste after the selection.
    PasteAfter = "paste_after",
    /// Paste before the selection.
    PasteBefore = "paste_before",
    /// Replace the selection by what was copied.
    ReplaceWithYanked = "replace_with_yanked",
    /// Copy to the clipboard.
    YankToClipboard = "yank_to_clipboard",
    /// Copy only the main selection to the clipboard.
    YankMainSelectionToClipboard = "yank_main_selection_to_clipboard",
    /// Paste from the clipboard after the selection.
    PasteClipboardAfter = "paste_clipboard_after",
    /// Paste from the clipboard before the selection.
    PasteClipboardBefore = "paste_clipboard_before",
    /// Replace the selection by what is in the clipboard.
    ReplaceSelectionsWithClipboard = "replace_selections_with_clipboard",
    /// Use the register that is named next.
    SelectRegister = "select_register",
    /// Replace every selected character by one.
    Replace = "replace",
    /// Swap small and capital letters.
    SwitchCase = "switch_case",
    /// Make letters small.
    SwitchToLowercase = "switch_to_lowercase",
    /// Make letters capital.
    SwitchToUppercase = "switch_to_uppercase",
    /// Join lines into one.
    JoinSelections = "join_selections",
    /// Join lines into one, and select the spaces between them.
    JoinSelectionsSpace = "join_selections_space",
    /// Move lines further in.
    Indent = "indent",
    /// Move lines further out.
    Unindent = "unindent",
    /// Put selections below each other.
    AlignSelections = "align_selections",
    /// Put quotation marks or brackets around the selection.
    SurroundAdd = "surround_add",
    /// Replace the pair around the cursor by another.
    SurroundReplace = "surround_replace",
    /// Delete the pair around the cursor.
    SurroundDelete = "surround_delete",
    /// Add an empty line above.
    AddNewlineAbove = "add_newline_above",
    /// Add an empty line below.
    AddNewlineBelow = "add_newline_below",
    /// Count a selected number or date up.
    Increment = "increment",
    /// Count a selected number or date down.
    Decrement = "decrement",
    /// Undo the last change.
    Undo = "undo",
    /// Do again what was undone.
    Redo = "redo",
}
