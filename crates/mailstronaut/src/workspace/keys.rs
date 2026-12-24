//! Keyboard shortcuts, and what each of them does.

use gpui::base::actions::{SelectLeft, SelectRight};
use gpui::{Context, InteractiveElement as _, KeyBinding, Window};
use mailstronaut_core::{reply::Kind, store::browse::Scope, store::folders::FolderRole};
use mailstronaut_mail::imap::FlagChange;

use super::{
    Archive, ComposeMessage, ExportConfiguration, FocusLinks, FocusMessages, FocusReader,
    FocusSearch, Forward, LeaveSearch, Panes, ReaderMode, RefreshCache, ReloadConfiguration, Reply,
    ReplyAll, ShowAccounts, ShowDrafts, ShowInbox, ShowReminders, ToggleAppearance, ToggleRead,
    ToggleStar, Translate, Trash, View, Workspace,
};

impl Workspace {
    pub(super) fn bind_keys(cx: &mut Context<Self>) {
        cx.bind_keys([
            KeyBinding::new("ctrl-k", FocusSearch, Some("Mailstronaut")),
            KeyBinding::new("ctrl-r", RefreshCache, Some("Mailstronaut")),
            KeyBinding::new("ctrl-shift-d", ToggleAppearance, Some("Mailstronaut")),
            KeyBinding::new("ctrl-shift-t", FocusReader, Some("Mailstronaut")),
            KeyBinding::new("ctrl-shift-l", FocusLinks, Some("Mailstronaut")),
            KeyBinding::new("ctrl-l", FocusMessages, Some("Mailstronaut")),
            KeyBinding::new("ctrl-,", ShowAccounts, Some("Mailstronaut")),
            KeyBinding::new("ctrl-1", ShowInbox, Some("Mailstronaut")),
            KeyBinding::new("ctrl-shift-r", ReloadConfiguration, Some("Mailstronaut")),
            KeyBinding::new("ctrl-shift-e", ExportConfiguration, Some("Mailstronaut")),
            KeyBinding::new("ctrl-n", ComposeMessage, Some("Mailstronaut")),
            KeyBinding::new("ctrl-2", ShowDrafts, Some("Mailstronaut")),
            KeyBinding::new("ctrl-3", ShowReminders, Some("Mailstronaut")),
            KeyBinding::new("alt-r", Reply, Some("Mailstronaut")),
            KeyBinding::new("alt-a", ReplyAll, Some("Mailstronaut")),
            KeyBinding::new("alt-f", Forward, Some("Mailstronaut")),
            KeyBinding::new("alt-u", ToggleRead, Some("Mailstronaut")),
            KeyBinding::new("alt-s", ToggleStar, Some("Mailstronaut")),
            KeyBinding::new("alt-t", Translate, Some("Mailstronaut")),
            KeyBinding::new("alt-e", Archive, Some("Mailstronaut")),
            KeyBinding::new("alt-d", Trash, Some("Mailstronaut")),
            // Only where Delete cannot mean a character.
            KeyBinding::new("delete", Trash, Some("MailRows > List")),
            KeyBinding::new("delete", Trash, Some("Mailstronaut > MailHtml")),
            // Into the open message and out of it again. Columns of the list come before it.
            KeyBinding::new("left", SelectLeft, Some("MailRows > List")),
            KeyBinding::new("right", SelectRight, Some("MailRows > List")),
            KeyBinding::new("left", SelectLeft, Some("Mailstronaut > MailHtml")),
            KeyBinding::new("escape", LeaveSearch, Some("Mailstronaut")),
            // The list would only forget its selection, before anything else was asked.
            // The folders one can move mail to are a list as well, and keep their Escape.
            KeyBinding::new("escape", LeaveSearch, Some("MailRows > List")),
        ]);
    }

    pub(super) fn with_actions(root: gpui::Div, cx: &Context<Self>) -> gpui::Div {
        root.on_action(cx.listener(|this, _: &ComposeMessage, window, cx| {
            if this.composer.read(cx).has_store() {
                this.compose(window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ShowDrafts, _, cx| {
            this.show_compose(cx);
        }))
        .on_action(cx.listener(|this, _: &ShowReminders, window, cx| {
            this.show_view(View::Reminders, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Reply, window, cx| {
            if this.view == View::Mail {
                this.respond(Kind::Reply, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ReplyAll, window, cx| {
            if this.view == View::Mail {
                this.respond(Kind::ReplyAll, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &Forward, window, cx| {
            if this.view == View::Mail {
                this.respond(Kind::Forward, window, cx);
            }
        }))
        .on_action(cx.listener(Self::step_back))
        .on_action(cx.listener(Self::enter_message))
        .on_action(cx.listener(Self::enter_list))
        .on_action(cx.listener(|this, _: &ToggleRead, window, cx| {
            if this.view == View::Mail {
                this.toggle_commanded(FlagChange::Seen, window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ToggleStar, window, cx| {
            if this.view == View::Mail {
                this.toggle_commanded(FlagChange::Starred, window, cx);
            }
        }))
        .on_action(cx.listener(Self::toggle_translation))
        .on_action(cx.listener(|this, _: &Archive, window, cx| {
            let rows = this.commanded(window, cx);
            this.move_to_role(rows, FolderRole::Archive, window, cx);
        }))
        .on_action(cx.listener(|this, _: &Trash, window, cx| {
            let rows = this.commanded(window, cx);
            this.move_to_role(rows, FolderRole::Trash, window, cx);
        }))
        .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
            if this.view != View::Mail {
                this.show_inbox(window, cx);
            }
            // The search stands on top of the list.
            this.uncover_list(window, cx);
            this.search.update(cx, |input, cx| input.focus(window, cx));
        }))
        .on_action(cx.listener(|this, _: &RefreshCache, window, cx| this.sync_now(window, cx)))
        .on_action(cx.listener(|this, _: &ToggleAppearance, window, cx| {
            this.toggle_appearance(window, cx);
        }))
        .on_action(cx.listener(|this, _: &FocusMessages, window, cx| {
            if this.view != View::Mail {
                this.show_inbox(window, cx);
            }
            this.uncover_list(window, cx);
            this.list.update(cx, |list, cx| list.focus(window, cx));
        }))
        .on_action(cx.listener(|this, _: &FocusReader, window, cx| {
            this.focus_reader(window, cx);
        }))
        .on_action(cx.listener(|this, _: &FocusLinks, window, cx| {
            if this.view == View::Mail
                && this.reader_mode == ReaderMode::Html
                && this.link_cancel.is_none()
                && !this.html_reader.read(cx).links().is_empty()
            {
                window.focus(&this.link_focus, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &ShowAccounts, window, cx| {
            this.show_view(View::Settings, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ShowInbox, window, cx| {
            this.go_to(Scope::Inbox, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ReloadConfiguration, window, cx| {
            this.load_configuration(window, cx);
        }))
        .on_action(cx.listener(|this, _: &ExportConfiguration, window, cx| {
            if this.view == View::Settings {
                this.export_configuration(window, cx);
            }
        }))
    }

    /// The message is the column to the right of the list.
    fn enter_message(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        if self.view == View::Mail
            && self.selected.is_some()
            && self.reader_mode == ReaderMode::Html
        {
            self.html_reader
                .update(cx, |reader, cx| reader.focus(window, cx));
        }
    }

    fn enter_list(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        if self.view == View::Mail && self.beside_list(Panes::of(window)) {
            self.list.update(cx, |list, cx| list.focus(window, cx));
        }
    }

    /// Escape: out of the answer, the choice, the message or the search, whichever is innermost.
    fn step_back(&mut self, _: &LeaveSearch, window: &mut Window, cx: &mut Context<Self>) {
        if self.view != View::Mail {
            cx.propagate();
        } else if self.composer.read(cx).is_focused(window, cx) {
            self.leave_reply(window, cx);
        } else if self.leave_choice(window, cx) {
            cx.notify();
        } else if self.selected.is_some() {
            self.back_to_list(window, cx);
        } else if self.leave_search(window, cx) {
            self.refresh(window, cx);
            self.list.update(cx, |list, cx| list.focus(window, cx));
        } else {
            cx.propagate();
        }
    }
}
