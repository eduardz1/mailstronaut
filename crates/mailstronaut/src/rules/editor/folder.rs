//! Where sorted mail goes.

use gpui::component::{
    searchable_list::{SearchableListItem, SearchableVec},
    select::SelectState,
};
use gpui::{App, AppContext as _, Context, Entity, SharedString, Window};
use mailstronaut_core::store::folders::{Folder, FolderRole, meant};

use super::Editor;

/// What a rule calls the archive.
const ARCHIVE: &str = "archive";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Place {
    /// By its name on the server.
    Folder(String),
    New,
    /// It stays where it is.
    Inbox,
}

#[derive(Clone)]
pub(super) struct Choice {
    place: Place,
    label: SharedString,
}

impl SearchableListItem for Choice {
    type Value = Place;
    fn title(&self) -> SharedString {
        self.label.clone()
    }
    fn value(&self) -> &Place {
        &self.place
    }
}

pub(super) type State = SelectState<SearchableVec<Choice>>;

pub(super) struct Places {
    folders: Vec<Folder>,
    pub(super) state: Entity<State>,
}

impl Places {
    pub(super) fn new(
        mut folders: Vec<Folder>,
        can_create: bool,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Self {
        folders.retain(|folder| {
            let own = matches!(folder.role, Some(FolderRole::Sent | FolderRole::Drafts));
            !folder.inbox && !own
        });
        folders.sort_by_key(|folder| (folder.role.is_some(), folder.label().to_lowercase()));
        let choice = |place, label: &str| Choice {
            place,
            label: SharedString::from(label.to_owned()),
        };
        let mut choices = vec![choice(Place::Inbox, "Keep in the inbox")];
        choices.extend(folders.iter().map(|folder| {
            let label = folder.label();
            let twice = folders.iter().filter(|other| other.label() == label);
            let place = Place::Folder(folder.name.clone());
            if twice.count() > 1 {
                choice(place, &format!("{label} ({})", folder.name))
            } else {
                choice(place, &label)
            }
        }));
        // The archive is created when something is archived.
        if !folders
            .iter()
            .any(|folder| folder.role == Some(FolderRole::Archive))
        {
            choices.push(choice(Place::Folder(ARCHIVE.into()), "Archive"));
        }
        if can_create {
            choices.push(choice(Place::New, "New folder…"));
        }
        let state = cx.new(|cx| {
            SelectState::new(SearchableVec::new(choices), None, window, cx).searchable(true)
        });
        Self { folders, state }
    }

    pub(super) fn chosen(&self, cx: &App) -> Option<Place> {
        self.state.read(cx).selected_value().cloned()
    }

    pub(super) fn choose(&self, place: &Place, window: &mut Window, cx: &mut Context<Editor>) {
        self.state
            .update(cx, |state, cx| state.set_selected_value(place, window, cx));
    }

    /// The one that a rule names. If it is gone, none.
    pub(super) fn choose_wanted(
        &self,
        wanted: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) {
        let place = wanted.map_or(Some(Place::Inbox), |wanted| {
            let folder = meant(self.folders.iter(), wanted).map(|folder| folder.name.clone());
            let archive = || (wanted.eq_ignore_ascii_case(ARCHIVE)).then(|| ARCHIVE.to_owned());
            folder.or_else(archive).map(Place::Folder)
        });
        if let Some(place) = place {
            self.choose(&place, window, cx);
        }
    }

    /// The folder with this name, or a new one, which has yet to be named.
    pub(super) fn choose_for(
        &self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> bool {
        let same = |folder: &&Folder| {
            let title = folder.label();
            let last = title.rsplit(['/', '.']).next().unwrap_or(&title);
            last.trim().eq_ignore_ascii_case(name)
        };
        let known = self.folders.iter().find(same);
        let place = known.map_or(Place::New, |folder| Place::Folder(folder.name.clone()));
        self.choose(&place, window, cx);
        known.is_none()
    }

    /// How a rule names a folder: as it is shown, if that is enough to find it again.
    pub(super) fn wanted(&self, name: &str) -> String {
        let folder = self.folders.iter().find(|folder| folder.name == name);
        let label = match folder {
            Some(folder) if folder.role.is_some() => folder
                .role
                .map_or("", FolderRole::label)
                .to_ascii_lowercase(),
            Some(folder) => folder.label(),
            None => return name.to_owned(),
        };
        let found = meant(self.folders.iter(), &label);
        if found.is_some_and(|found| found.name == name) {
            label
        } else {
            name.to_owned()
        }
    }
}

/// How people call the website at a host.
pub(super) fn name_for(host: &str) -> String {
    const KNOWN: [&str; 4] = ["GitHub", "GitLab", "Gitea", "Forgejo"];
    let mut parts = host.split('.');
    let known = KNOWN
        .iter()
        .find(|name| (host.split('.')).any(|part| part.eq_ignore_ascii_case(name)));
    known.map_or_else(
        || {
            let first = parts.next().unwrap_or(host);
            let mut letters = first.chars();
            let start = letters.next().into_iter().flat_map(char::to_uppercase);
            start.chain(letters).collect()
        },
        |name| (*name).to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::name_for;

    #[test]
    fn a_folder_is_called_like_the_website() {
        assert_eq!(name_for("github.com"), "GitHub");
        assert_eq!(name_for("gitlab.example.test"), "GitLab");
        assert_eq!(name_for("git.example.test"), "Git");
    }
}
