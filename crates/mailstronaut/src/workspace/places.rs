//! The sidebar and the views it leads to.

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    label::Label,
    sidebar::{Sidebar, SidebarGroup, SidebarItem as _, SidebarMenu, SidebarMenuItem},
};
use gpui::{
    AnyElement, App, Context, IntoElement, ParentElement as _, Styled, Window, div,
    prelude::FluentBuilder as _,
};
use mailstronaut_config::Account;
use mailstronaut_core::{
    store::browse::Scope,
    store::folders::{Folder, FolderRole},
};
use std::collections::HashSet;

use super::{
    Folders, ReaderMode, ToggleAppearance, View, Workspace,
    rail::{self, Entry},
};
use crate::keymap::hint;
use crate::motion::turning;

const fn folder_icon(folder: &Folder) -> AssetIcon {
    match folder.role {
        _ if folder.inbox => AssetIcon::Inbox,
        Some(FolderRole::Sent) => AssetIcon::Send,
        Some(FolderRole::Drafts) => AssetIcon::FilePen,
        Some(FolderRole::Trash) => AssetIcon::Trash,
        Some(FolderRole::Archive) => AssetIcon::Archive,
        Some(FolderRole::Junk) => AssetIcon::Ban,
        None => AssetIcon::Folder,
    }
}

impl Workspace {
    pub(super) fn account_folders(&self, account: &str) -> impl Iterator<Item = &Folder> {
        self.folders
            .iter()
            .filter(move |folder| folder.account == account)
    }

    /// Put a page in the place of the mail, which then no longer counts as being read.
    pub(super) fn leave_mail(&mut self, page: View, cx: &mut Context<Self>) {
        self.forget_page();
        self.view = page;
        self.settings_place = None;
        self.read_gate.visibility(false);
        self.html_reader
            .update(cx, crate::html_reader::HtmlReader::hide);
        cx.notify();
    }

    /// Show a page other than the mail and the composer.
    pub(super) fn show_view(&mut self, page: View, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_mail(page, cx);
        self.check_rules(cx);
        self.composer.update(cx, |composer, cx| composer.flush(cx));
        window.focus(&self.focus, cx);
    }

    pub(super) fn show_inbox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(Scope::Inbox, window, cx);
    }

    /// Show a place the reader chose, which is all of it rather than an earlier search in it.
    pub(super) fn go_to(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_search(window, cx);
        self.navigate(scope, window, cx);
        self.uncover_list(window, cx);
    }

    /// The folder that is shown, if it is a single one.
    pub(super) fn shown_folder(&self) -> Option<&Folder> {
        let Scope::Folder { folder, .. } = &self.scope else {
            return None;
        };
        self.folders.iter().find(|row| row.id == *folder)
    }

    /// Account and name on the server of the folder that is shown.
    fn current_folder(&self) -> Option<(String, String)> {
        let shown = self.shown_folder()?;
        Some((shown.account.clone(), shown.name.clone()))
    }

    /// Whether the folder that is shown was deleted by another program.
    pub(super) fn folder_is_gone(&self) -> bool {
        matches!(self.scope, Scope::Folder { .. }) && self.current_folder().is_none()
    }

    pub(super) fn navigate(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if self.scope != scope {
            self.scope = scope;
            self.browse = crate::mailbox::Browse::default();
            self.clear_page(window, cx);
        }
        // The common folders are in every pass; this covers any other one.
        let open = self.current_folder();
        self.sync_session
            .update(cx, |session, _| session.open_folder(open));
        self.view = View::Mail;
        self.composer.update(cx, |composer, cx| composer.flush(cx));
        self.read_gate.visibility(window.is_window_active());
        window.focus(&self.focus, cx);
        self.refresh(window, cx);
        if self.open.mode == ReaderMode::Html {
            self.present_html(cx);
        }
        cx.notify();
    }

    /// Unread mail worth a badge: mail in Sent, Drafts or Trash asks for nothing.
    fn unread_badge(&self, folder: &Folder) -> usize {
        match folder.role {
            Some(FolderRole::Sent | FolderRole::Drafts | FolderRole::Trash) => 0,
            _ => self.unread.get(&folder.id).copied().unwrap_or_default(),
        }
    }

    /// Where the accounts keep what they take for spam.
    pub(super) fn junk(&self) -> impl Iterator<Item = &Folder> {
        let folders = self.folders.iter();
        folders.filter(|folder| folder.role == Some(FolderRole::Junk))
    }

    fn unread_in(&self, account: Option<&str>) -> usize {
        self.folders
            .iter()
            .filter(|folder| {
                folder.inbox && account.is_none_or(|account| folder.account == account)
            })
            .map(|folder| self.unread_badge(folder))
            .sum()
    }

    /// The unread mail of the place that is shown.
    pub(super) fn unread_here(&self) -> usize {
        match (&self.view, &self.scope) {
            (View::Mail, Scope::Inbox | Scope::Kept) => self.unread_in(None),
            (View::Mail, Scope::Account(account)) => self.unread_in(Some(account)),
            (View::Mail, Scope::Junk) => self.junk().map(|folder| self.unread_badge(folder)).sum(),
            (View::Mail, Scope::Folder { folder, .. }) => self
                .folders
                .iter()
                .find(|other| other.id == *folder)
                .map_or(0, |folder| self.unread_badge(folder)),
            _ => 0,
        }
    }

    /// A quiet number: thousands of unread messages are a fact, not an alarm.
    pub(super) fn count(count: usize, cx: &App) -> Label {
        let text = match count {
            0 => String::new(),
            1..10_000 => count.to_string(),
            _ => format!("{}k", count / 1000),
        };
        Label::new(text)
            .flex_shrink_0()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
    }

    fn count_label(place: &str, count: usize, window: &mut Window, cx: &mut App) -> AnyElement {
        let label = Self::count(count, cx);
        turning(format!("count {place}"), count, label, window, cx)
    }

    /// The views of all accounts, each with what waits there.
    /// Each with its number, and whether that asks for something. Drafts and spam can wait.
    fn mail_routes(
        &self,
        attention: usize,
        cx: &Context<Self>,
    ) -> Vec<(SidebarMenuItem, usize, bool)> {
        let overdue = self.reminders.read(cx).overdue(cx);
        let unread = self.unread_in(None);
        let spam: usize = self.junk().map(|folder| self.unread_badge(folder)).sum();
        let junk = self.junk().next().map(|_| {
            let item = SidebarMenuItem::new("Junk")
                .icon(AssetIcon::Ban)
                .active(self.view == View::Mail && self.scope == Scope::Junk)
                .suffix(move |window, cx| Self::count_label("junk", spam, window, cx))
                .on_click(cx.listener(|this, _, window, cx| {
                    Self::hide_places(window, cx);
                    this.go_to(Scope::Junk, window, cx);
                }));
            (item, spam, false)
        });
        let mut routes = vec![
            (
                SidebarMenuItem::new("Inbox")
                    .icon(IconName::Inbox)
                    .active(self.view == View::Mail && self.scope == Scope::Inbox)
                    .suffix(move |window, cx| Self::count_label("inbox", unread, window, cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        Self::hide_places(window, cx);
                        this.go_to(Scope::Inbox, window, cx);
                    })),
                unread,
                true,
            ),
            (
                SidebarMenuItem::new("Drafts & outbox")
                    .icon(AssetIcon::FilePen)
                    .active(self.view == View::Compose)
                    .suffix(move |window, cx| Self::count_label("drafts", attention, window, cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        Self::hide_places(window, cx);
                        this.show_compose(cx);
                    })),
                attention,
                false,
            ),
            (
                SidebarMenuItem::new("Reminders")
                    .icon(AssetIcon::AlarmClock)
                    .active(self.view == View::Reminders)
                    .suffix(move |window, cx| Self::count_label("reminders", overdue, window, cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        Self::hide_places(window, cx);
                        this.show_view(View::Reminders, window, cx);
                    })),
                overdue,
                true,
            ),
        ];
        routes.extend(junk);
        routes
    }

    pub(super) fn account_label(&self, account: &Account) -> String {
        // One person's accounts often carry the same name; then only their short names in
        // the configuration tell them apart, and all are labelled alike.
        let duplicate = self.declaration.active().is_some_and(|config| {
            let names: HashSet<_> = config
                .accounts
                .iter()
                .map(|other| &other.display_name)
                .collect();
            names.len() < config.accounts.len()
        });
        if duplicate {
            account.id.clone()
        } else {
            account.display_name.clone()
        }
    }

    fn folder_item(
        &self,
        folder: &Folder,
        account: &Account,
        cx: &Context<Self>,
    ) -> SidebarMenuItem {
        let scope = Scope::Folder {
            account: account.id.clone(),
            folder: folder.id,
        };
        let unread = self.unread_badge(folder);
        let place = format!("folder {}", folder.id);
        SidebarMenuItem::new(folder.label())
            .icon(folder_icon(folder))
            .suffix(move |window, cx| Self::count_label(&place, unread, window, cx))
            .accessibility_label(format!(
                "{} · {} · {unread} unread",
                account.display_name,
                folder.label()
            ))
            .active(self.view == View::Mail && self.scope == scope)
            .on_click(cx.listener(move |this, _, window, cx| {
                Self::hide_places(window, cx);
                this.go_to(scope.clone(), window, cx);
            }))
    }

    /// Without room for its folders, the account itself is where one is in any of them.
    fn account_item(&self, account: &Account, rail: bool, cx: &Context<Self>) -> SidebarMenuItem {
        let scope = Scope::Account(account.id.clone());
        let inside = self.view == View::Mail
            && matches!(&self.scope, Scope::Folder { account: other, .. } if *other == account.id);
        let unread = self.unread_in(Some(&account.id));
        let place = account.id.clone();
        SidebarMenuItem::new(self.account_label(account))
            .icon(Icon::new(AssetIcon::AtSign).text_color(crate::hues::of(&account.id, cx)))
            .suffix(move |window, cx| Self::count_label(&place, unread, window, cx))
            .accessibility_label(format!(
                "All mail · {} · {}",
                account.display_name, account.id
            ))
            .active(self.view == View::Mail && self.scope == scope || rail && inside)
            .default_open(inside)
            .click_to_open(true)
            .click_to_toggle(false)
            .on_click(cx.listener(move |this, _, window, cx| {
                Self::hide_places(window, cx);
                this.go_to(scope.clone(), window, cx);
            }))
            .children(
                self.account_folders(&account.id)
                    .map(|folder| self.folder_item(folder, account, cx)),
            )
    }

    pub(super) fn sidebar(
        &self,
        shown: Folders,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let attention = self.composer.read(cx).attention();
        let rail = shown == Folders::Rail;
        let config = self.declaration.active();
        let accounts = config.map_or(&[][..], |config| &config.accounts);
        let items = accounts
            .iter()
            .map(|account| self.account_item(account, rail, cx));
        let routes = self.mail_routes(attention, cx);
        let (routes, accounts): (Vec<_>, Vec<_>) = if rail {
            let names: Vec<_> = accounts
                .iter()
                .map(|account| self.account_label(account))
                .collect();
            // A line stands for the heading, which has no room.
            let line = SidebarMenu::new()
                .mt_2()
                .pt_2()
                .border_t_1()
                .border_color(cx.theme().sidebar_border);
            let signed = items.zip(accounts).zip(rail::signs(&names));
            let signed = signed.map(|((item, account), sign)| {
                let colour = crate::hues::of(&account.id, cx);
                Entry::account(item, sign, colour)
            });
            (
                routes
                    .into_iter()
                    .map(|(item, count, asks)| {
                        let entry = Entry::counted(item, count);
                        if asks { entry } else { entry.calm() }
                    })
                    .collect(),
                std::iter::once(Entry::menu(line)).chain(signed).collect(),
            )
        } else {
            let routes = routes.into_iter().map(|(item, ..)| item);
            (
                vec![Entry::menu(SidebarMenu::new().children(routes))],
                vec![Entry::menu(SidebarMenu::new().children(items))],
            )
        };
        // Whatever it is in draws the line beside it.
        Sidebar::new("mail-sidebar")
            .border_r_0()
            // The light behind the whole pane, or the sheet, shows through.
            .bg(gpui::transparent_black())
            .map(|bar| {
                if rail {
                    bar.collapsed(true)
                } else {
                    bar.w_full().collapsible(false)
                }
            })
            .child(SidebarGroup::new("Mail").children(routes))
            .child(SidebarGroup::new("Accounts").children(accounts))
            .footer(self.sidebar_footer(rail, window, cx))
    }

    fn sidebar_footer(
        &self,
        rail: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        // In a short window it is only in the tooltip of the button that looks for mail.
        let updated = self
            .updated()
            .filter(|_| !rail && !super::Layout::of(window).short);
        let commands = div()
            .w_full()
            .flex()
            .when(rail, Styled::flex_col)
            .items_center()
            .gap_1()
            .child(
                div().when(!rail, Styled::flex_1).min_w_0().child(
                    SidebarMenuItem::new("Settings")
                        .icon(IconName::Settings)
                        .active(self.view == View::Settings)
                        .collapsed(rail)
                        .on_click(cx.listener(|this, _, window, cx| {
                            Self::hide_places(window, cx);
                            this.show_view(View::Settings, window, cx);
                        }))
                        .render("settings-navigation", window, cx),
                ),
            )
            .child(
                Button::new("appearance")
                    .ghost()
                    .small()
                    .icon(AssetIcon::SunMoon)
                    .accessibility_label("Toggle light and dark appearance")
                    .tooltip(hint("Toggle appearance", &ToggleAppearance, cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_appearance(window, cx);
                    })),
            );
        div()
            .w_full()
            .py_1()
            .flex()
            .flex_col()
            .gap_1()
            .children(updated.map(|updated| {
                Label::new(updated)
                    .px_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
            }))
            .child(commands)
    }
}
