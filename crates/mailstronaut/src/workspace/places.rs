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
    Folders, ReaderMode, View, Workspace,
    rail::{self, Entry},
};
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
        self.cancel_reader_requests();
        self.view = page;
        self.read_gate.visibility(false);
        self.html_reader
            .update(cx, crate::html_reader::HtmlReader::hide);
        cx.notify();
    }

    /// Show a page other than the mail and the composer.
    pub(super) fn show_view(&mut self, page: View, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_mail(page, cx);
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

    pub(super) fn navigate(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        if self.scope != scope {
            self.scope = scope;
            self.browse = crate::mailbox::Browse::default();
            self.clear_page(window, cx);
        }
        self.view = View::Mail;
        self.composer.update(cx, |composer, cx| composer.flush(cx));
        self.read_gate.visibility(window.is_window_active());
        window.focus(&self.focus, cx);
        self.refresh(window, cx);
        if self.reader_mode == ReaderMode::Html {
            self.present_html(cx);
        }
        cx.notify();
    }

    /// Unread mail worth a badge: mail in Sent, Drafts, Trash or Junk asks for nothing.
    fn unread_badge(&self, folder: &Folder) -> usize {
        match folder.role {
            Some(FolderRole::Sent | FolderRole::Drafts | FolderRole::Trash | FolderRole::Junk) => 0,
            _ => self.unread.get(&folder.id).copied().unwrap_or_default(),
        }
    }

    /// A quiet number: thousands of unread messages are a fact, not an alarm.
    fn count_label(place: &str, count: usize, window: &mut Window, cx: &mut App) -> AnyElement {
        let text = match count {
            0 => String::new(),
            1..10_000 => count.to_string(),
            _ => format!("{}k", count / 1000),
        };
        let label = Label::new(text)
            .flex_shrink_0()
            .text_xs()
            .text_color(cx.theme().muted_foreground);
        turning(format!("count {place}"), count, label, window, cx)
    }

    fn mail_routes(&self, attention: usize, cx: &Context<Self>) -> SidebarMenu {
        let overdue = self.reminders.read(cx).overdue(cx);
        let unread: usize = self
            .folders
            .iter()
            .filter(|folder| folder.inbox)
            .map(|folder| self.unread_badge(folder))
            .sum();
        SidebarMenu::new()
            .child(
                SidebarMenuItem::new("Inbox")
                    .icon(IconName::Inbox)
                    .active(self.view == View::Mail && self.scope == Scope::Inbox)
                    .suffix(move |window, cx| Self::count_label("inbox", unread, window, cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        Self::hide_places(window, cx);
                        this.go_to(Scope::Inbox, window, cx);
                    })),
            )
            .child(
                SidebarMenuItem::new("Drafts & outbox")
                    .icon(AssetIcon::FilePen)
                    .active(self.view == View::Compose)
                    .suffix(move |window, cx| Self::count_label("drafts", attention, window, cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        Self::hide_places(window, cx);
                        this.show_compose(cx);
                    })),
            )
            .child(
                SidebarMenuItem::new("Reminders")
                    .icon(AssetIcon::AlarmClock)
                    .active(self.view == View::Reminders)
                    .suffix(move |window, cx| Self::count_label("reminders", overdue, window, cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        Self::hide_places(window, cx);
                        this.show_view(View::Reminders, window, cx);
                    })),
            )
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
        let wire = folder.name.clone();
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
                // Standard folders already sync; this covers any other folder.
                if let Scope::Folder { account, .. } = &scope {
                    this.sync_session
                        .read(cx)
                        .include_folder(account, wire.clone());
                }
            }))
    }

    fn account_item(&self, account: &Account, cx: &Context<Self>) -> SidebarMenuItem {
        let scope = Scope::Account(account.id.clone());
        let unread = self
            .account_folders(&account.id)
            .filter(|folder| folder.inbox)
            .map(|folder| self.unread_badge(folder))
            .sum();
        let place = account.id.clone();
        SidebarMenuItem::new(self.account_label(account))
            .icon(Icon::new(AssetIcon::AtSign).text_color(crate::hues::of(&account.id, cx)))
            .suffix(move |window, cx| Self::count_label(&place, unread, window, cx))
            .accessibility_label(format!(
                "All mail · {} · {}",
                account.display_name, account.id
            ))
            .active(self.view == View::Mail && self.scope == scope)
            .default_open(false)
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
            .map(|account| self.account_item(account, cx));
        let accounts: Vec<_> = if rail {
            let names: Vec<_> = accounts
                .iter()
                .map(|account| self.account_label(account))
                .collect();
            let colours = accounts
                .iter()
                .map(|account| crate::hues::of(&account.id, cx));
            // A line stands for the heading, which has no room.
            let line = SidebarMenu::new()
                .mt_2()
                .pt_2()
                .border_t_1()
                .border_color(cx.theme().sidebar_border);
            let signed = items.zip(rail::signs(&names).into_iter().zip(colours));
            let signed = signed.map(|(item, (sign, colour))| Entry::account(item, sign, colour));
            std::iter::once(Entry::menu(line)).chain(signed).collect()
        } else {
            vec![Entry::menu(SidebarMenu::new().children(items))]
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
            .child(SidebarGroup::new("Mail").child(Entry::menu(self.mail_routes(attention, cx))))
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
                    .tooltip("Toggle appearance · Ctrl+Shift+D")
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
