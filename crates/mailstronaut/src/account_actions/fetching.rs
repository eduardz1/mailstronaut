//! What is fetched only because the user asked: older mail and large attachments.

use std::sync::Arc;

use mailstronaut_config::Account;
use mailstronaut_core::{
    store::{flags, sorting::Sorter},
    sync,
    worker::Handle,
};
use mailstronaut_mail::imap;
use tokio_util::sync::CancellationToken;

use super::{Access, CANCELLED, SyncFailure};

/// One request for older mail stops after this many new messages.
const OLDER_MESSAGES: u32 = 50;

/// Or after this many UID windows, so that a folder of cached mail cannot hold it for long.
const OLDER_WINDOWS: u32 = 64;

/// What one request for older mail did.
#[derive(Clone, Copy, Debug)]
pub struct Older {
    pub downloaded: u32,
    /// Where the next request continues, or `None` at the beginning of the folder.
    pub resume: Option<sync::Position>,
}

impl Access {
    /// Make a folder on the server, so that mail can go there at once.
    pub async fn create_folder(
        &self,
        store: &Handle,
        account: &Account,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        let opened = self.foreground(cancel).await?;
        let _permit = cancel
            .run_until_cancelled(self.connections.acquire())
            .await
            .ok_or(CANCELLED)?
            .map_err(|_| "Mail connection queue is unavailable.")?;
        let mut connection = Self::connect(&opened, account, cancel)
            .await
            .map_err(SyncFailure::text)?;
        let made = sync::create(&mut connection, name, &account.folders, cancel).await;
        let made = made.map_err(|error| error.to_string())?;
        store
            .ensure_folder(account.id.clone(), made, false)
            .await
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Fetch mail from before the automatic sync window, for an explicit request. It walks
    /// back through the whole folder rather than starting below the oldest cached UID,
    /// since UID order is not date order in mail that has been moved or imported.
    pub async fn fetch_older(
        &self,
        store: &Handle,
        account: &Account,
        folder: &str,
        inbox: bool,
        resume: Option<sync::Position>,
        cancel: &CancellationToken,
    ) -> Result<Older, String> {
        let opened = self.foreground(cancel).await?;
        let _permit = cancel
            .run_until_cancelled(self.connections.acquire())
            .await
            .ok_or(CANCELLED)?
            .map_err(|_| "Mail connection queue is unavailable.")?;
        let context = flags::context(account).map_err(|error| error.to_string())?;
        let mut connection = Self::connect(&opened, account, cancel)
            .await
            .map_err(SyncFailure::text)?;
        let mut request = sync::Request {
            account: &account.id,
            context: &context,
            folder,
            inbox,
            before: resume,
            earliest: 0,
            max_original: imap::MAX_ORIGINAL,
            unreadable: Vec::new(),
            suspect: None,
            sorter: Arc::new(Sorter::of(account)),
            arrived: &|| {},
        };
        let mut older = Older {
            downloaded: 0,
            resume,
        };
        for _ in 0..OLDER_WINDOWS {
            let page = sync::page(store, &mut connection, &request, cancel)
                .await
                .map_err(|error| error.to_string())?;
            older.downloaded += page.downloaded;
            older.resume = page.next_before;
            request.before = page.next_before;
            if page.next_before.is_none() || older.downloaded >= OLDER_MESSAGES {
                break;
            }
        }
        Ok(older)
    }

    /// Download one attachment that stayed on the server, for an explicit request. Its
    /// UID is only trusted if the folder's UID namespace is still the one it came from.
    pub async fn fetch_attachment(
        &self,
        store: &Handle,
        account: &Account,
        message: i64,
        section: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>, String> {
        let (folder, validity, uid) = store
            .location(account.id.clone(), message)
            .await
            .map_err(|error| error.to_string())?
            .ok_or("This message is no longer on the server.")?;
        let opened = self.foreground(cancel).await?;
        let _permit = cancel
            .run_until_cancelled(self.connections.acquire())
            .await
            .ok_or(CANCELLED)?
            .map_err(|_| "Mail connection queue is unavailable.")?;
        let mut connection = Self::connect_for(&opened, account, true, cancel)
            .await
            .map_err(SyncFailure::text)?;
        let position = connection
            .examine(&folder, cancel)
            .await
            .map_err(|error| error.to_string())?;
        if position.uid_validity() != Some(validity.get()) {
            return Err("This folder changed on the server. Sync, then try again.".into());
        }
        let (mime, content) = connection
            .part(uid, section, cancel)
            .await
            .map_err(|error| error.to_string())?
            .ok_or("This attachment is no longer on the server.")?;
        tokio::task::spawn_blocking(move || {
            mailstronaut_core::outline::decode_part(&mime, &content)
        })
        .await
        .ok()
        .flatten()
        .ok_or_else(|| "This attachment could not be decoded.".to_owned())
    }
}
