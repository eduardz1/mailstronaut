use std::collections::HashMap;

use super::{Scope, View, Workspace};
use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    Disableable as _, Selectable as _,
    button::{Button, ButtonVariants as _},
    combobox::{Combobox, ComboboxEvent, ComboboxState},
    searchable_list::{SearchableListItem, SearchableVec},
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement as _, SharedString, Styled as _,
    Subscription, Window, px,
};
use mailstronaut_core::store::folders::{Folder, FolderRole};

use crate::mailbox::Row;

#[derive(Clone)]
struct Destination {
    name: String,
    title: SharedString,
}

impl SearchableListItem for Destination {
    type Value = String;
    fn title(&self) -> SharedString {
        self.title.clone()
    }
    fn value(&self) -> &String {
        &self.name
    }
}

fn destinations<'a>(folders: impl Iterator<Item = &'a Folder>, scope: &Scope) -> Vec<Destination> {
    let mut options: Vec<_> = folders
        .filter(|folder| match scope {
            Scope::Folder { folder: source, .. } => *source != folder.id,
            Scope::Junk => folder.role != Some(FolderRole::Junk),
            Scope::Inbox | Scope::Kept | Scope::Account(_) => !folder.inbox,
        })
        .map(|folder| Destination {
            name: folder.name.clone(),
            title: folder.label().into(),
        })
        .collect();
    let mut counts = HashMap::new();
    for item in &options {
        *counts.entry(item.title.clone()).or_insert(0usize) += 1;
    }
    for item in &mut options {
        if counts[&item.title] > 1 {
            item.title = format!("{} ({})", item.title, item.name).into();
        }
    }
    options
}

pub(super) struct Picker {
    state: Entity<ComboboxState<SearchableVec<Destination>>>,
    empty: bool,
    /// What moves: the chosen rows, or the open message.
    rows: Vec<Row>,
    _events: Subscription,
}

impl Workspace {
    fn movable(&self, cx: &App) -> Vec<Row> {
        let chosen = self.chosen(cx);
        if chosen.len() > 1 {
            chosen
        } else {
            self.open.row.clone().into_iter().collect()
        }
    }

    pub(super) fn selection_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.movable(cx);
        // A list refreshed under an open picker must not close it.
        let same = self.move_picker.as_ref().is_some_and(|picker| {
            picker.rows.len() == rows.len()
                && picker
                    .rows
                    .iter()
                    .zip(&rows)
                    .all(|(old, new)| old.same_group(new))
        });
        if !same {
            self.reset_move_picker(window, cx);
        }
        cx.notify();
    }

    pub(super) fn reset_move_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.movable(cx);
        // Folders belong to one account, so mail of several has none in common.
        let Some(account) = rows
            .first()
            .map(|row| row.account.clone())
            .filter(|account| rows.iter().all(|row| &row.account == account))
        else {
            self.move_picker = None;
            return;
        };
        let choices = destinations(self.account_folders(&account), &self.scope);
        let empty = choices.is_empty();
        let state = cx.new(|cx| {
            ComboboxState::new(SearchableVec::new(choices), Vec::new(), window, cx).searchable(true)
        });
        let generation = self.open.generation;
        let revision = self.declaration.revision();
        let scope = self.scope.clone();
        let events = cx.subscribe_in(&state, window, move |this, picker, event, window, cx| {
            let ComboboxEvent::Confirm(values) = event else {
                return;
            };
            // With no initial selection, Escape and outside dismissal have no value.
            let [name] = values.as_slice() else { return };
            if this.view != View::Mail
                || generation != this.open.generation
                || revision != this.declaration.revision()
                || scope != this.scope
                || this
                    .move_picker
                    .as_ref()
                    .is_none_or(|active| &active.state != picker)
            {
                return;
            }
            let label = this
                .account_folders(&account)
                .find(|folder| &folder.name == name)
                .map(Folder::label);
            if let Some(label) = label
                && let Some(picker) = this.move_picker.take()
            {
                let moves = picker.rows.into_iter().map(|row| (row, name.clone()));
                this.move_rows(moves.collect(), label, window, cx);
                cx.notify();
            }
        });
        self.move_picker = Some(Picker {
            state,
            empty,
            rows,
            _events: events,
        });
    }

    /// With its name written out where there is room.
    pub(super) fn move_picker_control(&self, written: bool) -> AnyElement {
        let button = move || {
            let button = Button::new("move-to")
                .icon(AssetIcon::FolderInput)
                .accessibility_label("Move to folder")
                .tooltip("Move to folder");
            if written {
                button.outline().label("Move")
            } else {
                button.ghost()
            }
        };
        let Some(picker) = &self.move_picker else {
            return button().disabled(true).into_any_element();
        };
        let disabled = self.demo || picker.empty;
        Combobox::new(&picker.state)
            .search_placeholder("Search folders…")
            .menu_width(px(250.))
            .w_auto()
            .px_0()
            .appearance(false)
            .cleanable(false)
            .disabled(disabled)
            .render_trigger(move |trigger, _, _| {
                button().disabled(disabled).selected(trigger.is_open())
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailstronaut_core::store::folders::FolderRole;

    #[test]
    fn matching_display_labels_keep_distinct_server_destinations() {
        let folder = |id, name: &str, role| Folder {
            id,
            account: "a".into(),
            name: name.into(),
            uid_validity: None,
            inbox: id == 1,
            role,
        };
        let folders = [
            folder(1, "INBOX", None),
            folder(2, "Archive", None),
            folder(3, "All-Mail", Some(FolderRole::Archive)),
        ];
        let items = destinations(folders.iter(), &Scope::Inbox);
        assert_eq!(items.len(), 2);
        assert_ne!(items[0].title(), items[1].title());
        assert_eq!(items[0].value(), "Archive");
        assert_eq!(items[1].value(), "All-Mail");
        let from_archive = destinations(
            folders.iter(),
            &Scope::Folder {
                account: "a".into(),
                folder: 2,
            },
        );
        assert_eq!(from_archive[0].value(), "INBOX");
        assert_eq!(from_archive[1].value(), "All-Mail");
    }
}
