//! Rules that sort mail: asking for one, and using it on the mail that is there already.

use std::sync::Arc;

use gpui::component::{ActiveTheme as _, WindowExt as _, alert::Alert, button::Button};
use gpui::{
    AppContext as _, Context, IntoElement, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use mailstronaut_config::{Account, Rule};
use mailstronaut_core::store::{
    folders::{Folder, meant},
    personal::Reader,
    sorting::Sorter,
};

use super::{UNDO_GRACE, View, Workspace, selection::moving::Undo};
use crate::{
    notices::{complain, confirm},
    numbers::messages,
    rules::{
        editor::{Editor, Saved, Start, Tools},
        words,
    },
};

/// The rules whose folder is not there.
fn without_folder<'a>(
    account: &'a Account,
    folders: impl Iterator<Item = &'a Folder> + Clone,
) -> impl Iterator<Item = (usize, &'a str)> {
    let wanted = |(place, rule): (usize, &'a Rule)| Some((place, rule.move_to.as_deref()?));
    (account.rules.iter().enumerate())
        .filter_map(wanted)
        // The archive is created when something is archived.
        .filter(move |(_, name)| {
            !name.eq_ignore_ascii_case("archive") && meant(folders.clone(), name).is_none()
        })
}

/// What sorting did, in words.
fn outcome(saved: bool, moved: u64, marked: u64) -> String {
    let saved = saved.then(|| "Rule saved.".to_owned());
    let moved = (moved > 0).then(|| format!("Moved {}.", messages(moved)));
    let marked = (marked > 0).then(|| format!("Marked {}.", messages(marked)));
    let all: Vec<_> = [saved, moved, marked].into_iter().flatten().collect();
    if all.is_empty() {
        return "The rules change nothing in the inbox.".into();
    }
    all.join(" ")
}

impl Workspace {
    pub(super) fn edit_rule(
        &mut self,
        account: &str,
        start: Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let config = self.declaration.active().cloned();
        let account = config.and_then(|config| config.account(account).cloned());
        let Some((account, store)) = account.zip(self.handle()) else {
            return;
        };
        let folders = self.account_folders(&account.id).cloned().collect();
        let tools = Tools {
            store,
            runtime: self.runtime.clone(),
            access: self.account_access.clone(),
            preferences: self.preferences.clone(),
            cancel: self.lifetime.child_token(),
            label: (self.accounts.len() > 1).then(|| self.account_label(&account)),
        };
        let editor = cx.new(|cx| Editor::new(tools, account, folders, start, window, cx));
        self.rule_saved =
            Some(
                cx.subscribe_in(&editor, window, |this, _, saved: &Saved, window, cx| {
                    if saved.older {
                        let rules = vec![saved.rule.clone()];
                        this.sort_inbox(&saved.account, rules, true, window, cx);
                    } else {
                        confirm(outcome(true, 0, 0), window, cx);
                    }
                }),
            );
        let title = editor.read(cx).title();
        window.open_dialog(cx, move |dialog, _, _| {
            dialog.title(title).width(px(600.)).child(editor.clone())
        });
    }

    pub(super) fn sort_like_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.open.row.clone().filter(|_| !self.demo) {
            self.edit_rule(&row.account, Start::Message(row.id, None), window, cx);
        }
    }

    /// Use rules on all mail in the inbox, however old it is. They may have been `saved` for that.
    fn sort_inbox(
        &self,
        account: &Account,
        rules: Vec<Rule>,
        saved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let context = mailstronaut_core::store::flags::context(account).ok();
        let Some((handle, context)) = self.handle().zip(context) else {
            return;
        };
        crate::notices::progress("Sorting the inbox…", window, cx);
        let reader = Reader::of(account);
        let sorter = Arc::new(Sorter { reader, rules });
        let (id, whose) = (account.id.clone(), account.id.clone());
        let grace = i64::try_from(UNDO_GRACE.as_secs()).unwrap_or_default();
        let job = self
            .runtime
            .spawn(async move { handle.sort_inbox(id, sorter, context, grace).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                crate::notices::quiet(window, cx);
                match result {
                    Ok(Ok(done)) => {
                        let text = outcome(saved, done.moved.len() as u64, done.marked.into());
                        if done.moved.is_empty() {
                            confirm(text, window, cx);
                            this.sync_session.read(cx).wake_all();
                        } else {
                            Self::offer_undo(
                                text,
                                None,
                                Undo::Sorting(whose, done.moved),
                                window,
                                cx,
                            );
                        }
                    }
                    _ if saved => {
                        let text = "The rule is saved, but the inbox could not be sorted.";
                        complain(text, window, cx);
                    }
                    _ => complain("Unable to sort the inbox.", window, cx),
                }
                this.refresh_rows(window, cx);
            });
        })
        .detach();
    }

    pub(super) fn rules_event(
        &mut self,
        account: &str,
        event: crate::rules::list::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::rules::list::Event;
        match event {
            Event::Edit(place) => {
                let start = place.map_or(Start::Nothing, Start::Rule);
                self.edit_rule(account, start, window, cx);
            }
            Event::SortInbox => {
                let config = self.declaration.active().cloned();
                if let Some(account) = config.as_ref().and_then(|config| config.account(account)) {
                    self.sort_inbox(account, account.rules.clone(), false, window, cx);
                }
            }
        }
    }

    /// Tell the pages of Settings, while they are shown, which folders of rules are gone.
    pub(super) fn check_rules(&self, cx: &mut Context<Self>) {
        let config = self.declaration.active();
        let Some(config) = config.filter(|_| self.view == View::Settings) else {
            return;
        };
        for (account, view) in config.accounts.iter().zip(&self.account_views) {
            let missing = self.missing(account);
            let missing = missing.map(|(_, name)| name.to_owned()).collect();
            let rules = view.read(cx).rules.clone();
            rules.update(cx, |rules, cx| rules.look_again(missing, cx));
        }
    }

    fn missing<'a>(&'a self, account: &'a Account) -> impl Iterator<Item = (usize, &'a str)> {
        let folders = self.folders.iter().filter(|one| one.account == account.id);
        // Before the first look at the server only the inbox is known.
        let known = folders.clone().any(|folder| !folder.inbox);
        without_folder(account, folders).filter(move |_| known)
    }

    /// Mail that should be somewhere else piles up in the inbox without anybody knowing why.
    pub(super) fn missing_folder_alert(&self, cx: &Context<Self>) -> impl IntoElement {
        let config = self.declaration.active();
        let gone = config.into_iter().flat_map(|config| &config.accounts);
        let gone = gone.flat_map(|account| {
            let missing = self.missing(account);
            missing.map(move |(place, name)| (account, place, name))
        });
        let mut gone = gone.filter(|(account, _, name)| {
            let known = (account.id.clone(), (*name).to_owned());
            !self.known_missing.contains(&known)
        });
        div().when_some(gone.next(), |view, (account, place, name)| {
            let folder = words::folder(name);
            let known = (account.id.clone(), name.to_owned());
            let id = account.id.clone();
            view.p_2()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Alert::warning(
                        "rule-folder-gone",
                        format!("The folder “{folder}” is gone. Mail that a rule sends there stays in the inbox."),
                    )
                    .title(self.account_label(account))
                    .text_color(cx.theme().foreground)
                    .w_0()
                    .min_w_0()
                    .flex_1()
                    .on_close(cx.listener(move |this, _, _, cx| {
                        this.known_missing.insert(known.clone());
                        cx.notify();
                    })),
                )
                .child(
                    Button::new("change-rule")
                        .outline()
                        .label("Change rule")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.edit_rule(&id, Start::Rule(place), window, cx);
                        })),
                )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailstronaut_core::store::folders::FolderRole;

    #[test]
    fn sorting_says_what_it_did() {
        assert_eq!(outcome(true, 0, 0), "Rule saved.");
        assert_eq!(
            outcome(true, 1200, 1),
            "Rule saved. Moved 1,200 messages. Marked 1 message."
        );
        assert_eq!(outcome(false, 1, 0), "Moved 1 message.");
        assert_eq!(
            outcome(false, 0, 0),
            "The rules change nothing in the inbox."
        );
    }

    #[test]
    fn a_rule_without_its_folder_is_found() {
        let folder = |name: &str, role| Folder {
            id: 1,
            account: "a".into(),
            name: name.into(),
            uid_validity: None,
            inbox: false,
            role,
        };
        let account: Account = serde_json::from_value(serde_json::json!({
            "id": "a", "provider": "icloud", "address": "a@icloud.com", "displayName": "A",
            "userName": "a", "auth": { "kind": "password", "secretRef": "k" },
            "rules": [
                { "conditions": [{ "field": "from", "values": ["b"] }], "moveTo": "Lists" },
                { "conditions": [{ "field": "from", "values": ["b"] }], "star": true },
                { "conditions": [{ "field": "from", "values": ["b"] }], "moveTo": "junk" },
                { "conditions": [{ "field": "from", "values": ["b"] }], "moveTo": "archive" },
                { "conditions": [{ "field": "from", "values": ["b"] }], "moveTo": "Gone" },
            ],
        }))
        .expect("an account");
        let folders = [
            folder("Lists", None),
            folder("Spam", Some(FolderRole::Junk)),
        ];
        let missing: Vec<_> = without_folder(&account, folders.iter()).collect();
        assert_eq!(missing, [(4, "Gone")]);
    }
}
