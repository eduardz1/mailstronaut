//! Finding the folders of an account, and what each is for.

use crate::{store::folders::FolderRole, worker};
use mailstronaut_mail::imap::{self, Connection};
use tokio_util::sync::CancellationToken;

use super::Error;

const ROLES: [FolderRole; 5] = [
    FolderRole::Sent,
    FolderRole::Drafts,
    FolderRole::Trash,
    FolderRole::Archive,
    FolderRole::Junk,
];

/// Choose at most one folder per role.
///
/// An explicit configuration override wins, then the server's SPECIAL-USE attribute,
/// then a conventional name for servers without that extension. Wire names are matched,
/// never rewritten.
#[must_use]
pub fn folder_roles(
    folders: &[imap::Folder],
    overrides: &mailstronaut_config::Folders,
) -> Vec<(String, FolderRole)> {
    let selectable = || folders.iter().filter(|folder| folder.selectable);
    ROLES
        .into_iter()
        .filter_map(|role| {
            let (declared, attribute, names): (_, _, &[&str]) = match role {
                FolderRole::Sent => (
                    &overrides.sent,
                    "\\sent",
                    &[
                        "sent",
                        "sent mail",
                        "sent items",
                        "sent messages",
                        "envoyés",
                        "inviata",
                        "posta inviata",
                    ],
                ),
                FolderRole::Drafts => (
                    &overrides.drafts,
                    "\\drafts",
                    &["drafts", "draft", "brouillons", "bozze"],
                ),
                FolderRole::Trash => (
                    &overrides.trash,
                    "\\trash",
                    &[
                        "trash",
                        "deleted",
                        "deleted items",
                        "deleted messages",
                        "corbeille",
                        "cestino",
                    ],
                ),
                FolderRole::Archive => (
                    &overrides.archive,
                    "\\archive",
                    &["archive", "archives", "archivio"],
                ),
                FolderRole::Junk => (
                    &None,
                    "\\junk",
                    &[
                        "junk",
                        "spam",
                        "junk e-mail",
                        "indésirables",
                        "posta indesiderata",
                    ],
                ),
            };
            let leaf = |folder: &&imap::Folder| {
                let delimiter = folder.delimiter.as_deref().unwrap_or("/");
                let name = folder
                    .wire_name
                    .rsplit(delimiter)
                    .next()
                    .unwrap_or_default()
                    .to_lowercase();
                names.contains(&name.as_str())
            };
            declared
                .as_deref()
                .filter(|name| selectable().any(|folder| folder.wire_name == *name))
                .map(str::to_owned)
                .or_else(|| {
                    selectable()
                        .find(|folder| {
                            folder
                                .attributes
                                .iter()
                                .any(|value| value.eq_ignore_ascii_case(attribute))
                        })
                        .or_else(|| selectable().find(leaf))
                        // Gmail has no archive: mail outside the inbox is only in "All Mail".
                        .or_else(|| {
                            selectable().find(|folder| {
                                role == FolderRole::Archive
                                    && folder
                                        .attributes
                                        .iter()
                                        .any(|value| value.eq_ignore_ascii_case("\\all"))
                            })
                        })
                        .map(|folder| folder.wire_name.clone())
                })
                .map(|name| (name, role))
        })
        .collect()
}

/// The start of the names beside the account's standard folders, which some servers keep inside the
/// inbox.
fn beside(folders: &[imap::Folder], roles: &[(String, FolderRole)]) -> String {
    [FolderRole::Sent, FolderRole::Trash, FolderRole::Drafts]
        .into_iter()
        .find_map(|role| {
            let (name, _) = roles.iter().find(|(_, assigned)| *assigned == role)?;
            let delimiter = folders
                .iter()
                .find(|folder| folder.wire_name == *name)?
                .delimiter
                .as_deref()
                .filter(|delimiter| !delimiter.is_empty())?;
            name.rfind(delimiter)
                .map(|end| name[..end + delimiter.len()].to_owned())
        })
        // Gmail keeps its own there, and nobody else can.
        .filter(|start| !start.starts_with("[G"))
        .unwrap_or_default()
}

/// Name for a new Archive folder: the configured one, else beside the account's other standard
/// folders.
#[must_use]
pub fn archive_name(
    folders: &[imap::Folder],
    roles: &[(String, FolderRole)],
    overrides: &mailstronaut_config::Folders,
) -> String {
    let named = overrides.archive.clone();
    named.unwrap_or_else(|| format!("{}Archive", beside(folders, roles)))
}

/// Create a folder with a name for people, and return the one the server lists it by. One that
/// is there already does as well.
///
/// # Errors
/// Returns transport failures, and a refusal if the server has no such folder afterwards.
pub async fn create(
    connection: &mut Connection,
    shown: &str,
    overrides: &mailstronaut_config::Folders,
    cancel: &CancellationToken,
) -> Result<String, Error> {
    let folders = connection.folders(cancel).await?;
    let start = beside(&folders, &folder_roles(&folders, overrides));
    let name = format!("{start}{}", imap::wire_name(shown));
    connection.create_folder(&name, cancel).await?;
    let folders = connection.folders(cancel).await?;
    let mut created = folders.into_iter().map(|folder| folder.wire_name);
    created
        .find(|known| *known == name)
        .ok_or_else(|| imap::Error::Refused.into())
}

/// A folder whose mail is kept up to date.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Kept {
    /// Exact server wire name.
    pub name: String,
    /// It is neither the inbox nor one that every account has, or it is Junk.
    pub own: bool,
}

/// The folders to keep up to date besides the inbox, the most important first.
///
/// Trash is only read while it is open. Gmail's Important and Starred, and an All Mail that is not
/// the archive, only repeat what the others have.
#[must_use]
pub fn kept(folders: &[imap::Folder], roles: &[(String, FolderRole)], inbox: &str) -> Vec<Kept> {
    let is_inbox = |name: &str| {
        let standard = |name: &str| name.eq_ignore_ascii_case("INBOX");
        name == inbox || standard(name) && standard(inbox)
    };
    let role = |name: &str| roles.iter().find(|(known, _)| known == name);
    let repeats = |folder: &imap::Folder| {
        folder.attributes.iter().any(|value| {
            ["\\all", "\\flagged", "\\important"].contains(&value.to_lowercase().as_str())
        })
    };
    let mut kept: Vec<_> = folders
        .iter()
        .filter(|folder| folder.selectable && !is_inbox(&folder.wire_name))
        .filter_map(|folder| {
            let own = match role(&folder.wire_name) {
                Some((_, FolderRole::Trash)) => return None,
                Some((_, FolderRole::Junk)) => true,
                Some(_) => false,
                None if repeats(folder) => return None,
                None => true,
            };
            let name = folder.wire_name.clone();
            Some(Kept { name, own })
        })
        .collect();
    kept.sort_by_key(|folder| folder.own);
    kept
}

/// An account's folders, as the server lists them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Discovered {
    /// The folders with a standard purpose.
    pub roles: Vec<(String, FolderRole)>,
    /// The folders to keep up to date besides the inbox.
    pub kept: Vec<Kept>,
    /// A message was archived, but there is no Archive folder and the server refused one.
    pub archive_refused: bool,
    /// Moves were given up because the folder they lead to is gone.
    pub destination_gone: bool,
}

/// Discover selectable folders over an already authenticated connection.
///
/// Persists exact wire identities and roles without translating paths or fetching their mail.
/// An Archive folder is created only if the user archived something without having one.
/// # Errors
/// Returns redacted transport/storage errors; incomplete LIST results are not saved.
pub async fn discover(
    store: &worker::Handle,
    connection: &mut Connection,
    account: &str,
    context: &str,
    inbox: &str,
    overrides: &mailstronaut_config::Folders,
    cancel: &CancellationToken,
) -> Result<Discovered, Error> {
    let mut folders = connection.folders(cancel).await?;
    store.ensure_account(account.into()).await?;
    store
        .bind_mailbox_context(account.into(), context.into())
        .await?;
    let mut roles = folder_roles(&folders, overrides);
    let wanted = store.archive_wanted(account.into(), context.into()).await?;
    let archive = |roles: &[(String, FolderRole)]| {
        roles
            .iter()
            .find(|(_, role)| *role == FolderRole::Archive)
            .map(|(name, _)| name.clone())
    };
    if wanted && archive(&roles).is_none() {
        let name = archive_name(&folders, &roles, overrides);
        // Whether it was created, refused or there already, the server's list decides.
        connection.create_folder(&name, cancel).await?;
        folders = connection.folders(cancel).await?;
        roles = folder_roles(&folders, overrides);
    }
    let kept = kept(&folders, &roles, inbox);
    let names = folders
        .into_iter()
        .filter(|folder| folder.selectable)
        .map(|folder| folder.wire_name)
        .collect();
    let given_up = store
        .remember_folders(account.into(), names, inbox.into())
        .await?;
    store
        .assign_folder_roles(account.into(), roles.clone())
        .await?;
    let archive = archive(&roles);
    let archive_refused = wanted && archive.is_none();
    if wanted {
        store.settle_archive(account.into(), archive).await?;
    }
    Ok(Discovered {
        roles,
        kept,
        archive_refused,
        destination_gone: given_up > 0,
    })
}
