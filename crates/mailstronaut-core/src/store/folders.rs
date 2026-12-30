//! The folders of each account, as the server lists them.

use core::num::NonZeroU32;

use rusqlite::{OptionalExtension as _, TransactionBehavior, params};

use super::{Error, Store};

/// A discovered mailbox and its current server generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Folder {
    /// Stable local folder identity.
    pub id: i64,
    /// Owning configuration account ID.
    pub account: String,
    /// Exact opaque server wire name, never a filesystem component.
    pub name: String,
    /// UID namespace, absent until SELECT succeeds.
    pub uid_validity: Option<NonZeroU32>,
    /// Whether this folder participates in the unified inbox.
    pub inbox: bool,
    /// Standard purpose, if one is known.
    pub role: Option<FolderRole>,
}

impl Folder {
    /// The name to show: a standard role's, else the decoded server name. Only ever
    /// for display; `name` is what addresses the folder on the server.
    #[must_use]
    pub fn label(&self) -> String {
        match self.role {
            // Archived mail is in here, and so is everything else.
            Some(FolderRole::Archive) if gmail_folder(&self.name).is_some() => {
                folder_title(&self.name)
            }
            Some(role) => role.label().to_owned(),
            None => folder_title(&self.name),
        }
    }
}

/// The folder that a rule means with a name: as it is shown, as the server knows it, or its purpose.
/// Nothing is sorted into the inbox, or where the user's own mail is.
pub fn meant<'a>(
    folders: impl Iterator<Item = &'a Folder> + Clone,
    wanted: &str,
) -> Option<&'a Folder> {
    let own = |folder: &&Folder| {
        folder.inbox || matches!(folder.role, Some(FolderRole::Sent | FolderRole::Drafts))
    };
    let mut folders = folders.filter(|folder| !own(folder));
    let role = |folder: &Folder| folder.role.map(FolderRole::as_str);
    let mut rest = folders.clone();
    folders
        .find(|folder| folder.name == wanted || folder_title(&folder.name) == wanted)
        .or_else(|| {
            rest.find(|folder| role(folder).is_some_and(|role| role.eq_ignore_ascii_case(wanted)))
        })
}

/// The name of one of Gmail's own folders, without the container it keeps them in.
fn gmail_folder(name: &str) -> Option<&str> {
    ["[Gmail]/", "[Google Mail]/"]
        .into_iter()
        .find_map(|container| name.strip_prefix(container))
}

/// A folder's name for people: IMAP spells every inbox in capitals.
#[must_use]
pub fn folder_title(name: &str) -> String {
    if name.eq_ignore_ascii_case("INBOX") {
        "Inbox".into()
    } else {
        mailstronaut_mail::imap::display_name(gmail_folder(name).unwrap_or(name)).into_owned()
    }
}

/// The standard purpose of a folder, from configuration or server SPECIAL-USE.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FolderRole {
    /// Sent mail.
    Sent,
    /// Server-side drafts.
    Drafts,
    /// Reversible deletion target.
    Trash,
    /// Archive target.
    Archive,
    /// Spam.
    Junk,
}

impl FolderRole {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Sent => "sent",
            Self::Drafts => "drafts",
            Self::Trash => "trash",
            Self::Archive => "archive",
            Self::Junk => "junk",
        }
    }
    fn parse(value: Option<&str>) -> Option<Self> {
        match value? {
            "sent" => Some(Self::Sent),
            "drafts" => Some(Self::Drafts),
            "trash" => Some(Self::Trash),
            "archive" => Some(Self::Archive),
            "junk" => Some(Self::Junk),
            _ => None,
        }
    }
    /// Name shown instead of a provider-specific server path.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sent => "Sent",
            Self::Drafts => "Drafts",
            Self::Trash => "Trash",
            Self::Archive => "Archive",
            Self::Junk => "Junk",
        }
    }
}

impl Store {
    /// Add a discovered mailbox without resetting a known UID generation.
    ///
    /// # Errors
    /// Rejects invalid names, unknown accounts and database failures.
    pub fn ensure_folder(
        &mut self,
        account: &str,
        name: &str,
        inbox: bool,
    ) -> Result<Folder, Error> {
        if name.is_empty() || name.len() > 4096 || name.contains(['\r', '\n', '\0']) {
            return Err(Error::InvalidInput);
        }
        self.connection.execute("INSERT INTO folders(account_id, name, is_inbox) VALUES (?1, ?2, ?3) ON CONFLICT(account_id, name) DO UPDATE SET is_inbox=excluded.is_inbox", params![account, name, inbox])?;
        self.connection.query_row("SELECT id, account_id, name, uidvalidity, is_inbox, role FROM folders WHERE account_id=?1 AND name=?2", params![account, name], read_folder).map_err(Error::from)
    }

    /// Replace this account's folder roles after an authenticated folder listing.
    ///
    /// # Errors
    /// Rejects duplicate roles and storage failures.
    pub fn assign_folder_roles(
        &mut self,
        account: &str,
        roles: &[(String, FolderRole)],
    ) -> Result<(), Error> {
        let tx = self.connection.transaction()?;
        tx.execute(
            "UPDATE folders SET role=NULL WHERE account_id=?1",
            [account],
        )?;
        for (name, role) in roles {
            tx.execute(
                "UPDATE folders SET role=?3 WHERE account_id=?1 AND name=?2",
                params![account, name, role.as_str()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Commit SELECT's generation. A changed generation discards old server UID
    /// bindings and invalidates their pending operations, retaining original mail,
    /// reminder IDs, drafts, outbox and read/analysis history for reconciliation.
    ///
    /// # Errors
    /// Rejects a folder from another account or a database failure.
    pub fn select_folder(
        &mut self,
        account: &str,
        folder: i64,
        validity: NonZeroU32,
    ) -> Result<(), Error> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous: Option<Option<u32>> = tx
            .query_row(
                "SELECT uidvalidity FROM folders WHERE account_id=?1 AND id=?2",
                params![account, folder],
                |row| row.get(0),
            )
            .optional()?;
        let Some(previous) = previous else {
            return Err(Error::InvalidInput);
        };
        if previous != Some(validity.get()) {
            tx.execute(
                "DELETE FROM memberships WHERE account_id=?1 AND folder_id=?2",
                params![account, folder],
            )?;
            tx.execute("UPDATE pending_operations SET state='conflict' WHERE account_id=?1 AND folder_id=?2 AND state IN ('pending', 'submitted', 'failed')", params![account, folder])?;
            tx.execute(
                "UPDATE folders SET uidvalidity=?3,sorted_from=NULL WHERE account_id=?1 AND id=?2",
                params![account, folder, validity.get()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

pub(super) fn read_folder(row: &rusqlite::Row<'_>) -> rusqlite::Result<Folder> {
    Ok(Folder {
        id: row.get(0)?,
        account: row.get(1)?,
        name: row.get(2)?,
        uid_validity: row.get::<_, Option<u32>>(3)?.and_then(NonZeroU32::new),
        inbox: row.get(4)?,
        role: FolderRole::parse(row.get::<_, Option<String>>(5)?.as_deref()),
    })
}
