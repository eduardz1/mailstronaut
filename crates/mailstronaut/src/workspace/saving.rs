//! Saving files of a message.

use gpui::component::{
    WindowExt as _,
    notification::{Notification, NotificationDelivery},
};
use gpui::{Context, Window};

use super::{Workspace, say};

/// Identifies the progress notification, so that the result replaces it.
pub(super) struct AttachmentDownload;

impl Workspace {
    /// The chooser comes first, so that nothing is downloaded for a save that is cancelled.
    pub(super) fn save_remote_attachment(&self, index: usize, window: &Window, cx: &Context<Self>) {
        let (Some(row), Some(part), Some(store)) = (
            self.selected.clone(),
            self.opened_omitted
                .as_ref()
                .and_then(|omitted| omitted.attachments.get(index))
                .cloned(),
            self.handle(),
        ) else {
            return;
        };
        let Some(account) = self
            .declaration
            .active()
            .and_then(|config| config.accounts.iter().find(|item| item.id == row.account))
            .cloned()
        else {
            return;
        };
        let suggested = part
            .name
            .as_deref()
            .filter(|name| mailstronaut_mail::compose::valid_attachment_name(name))
            .unwrap_or("attachment")
            .to_owned();
        let directory = directories::UserDirs::new()
            .and_then(|dirs| {
                dirs.download_dir()
                    .map(std::path::Path::to_path_buf)
                    .or_else(|| Some(dirs.home_dir().to_path_buf()))
            })
            .unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&directory, Some(&suggested));
        let (runtime, access, cancel) = (
            self.runtime.clone(),
            self.account_access.clone(),
            self.account_lifetime.child_token(),
        );
        cx.spawn_in(window, async move |this, cx| {
            let Some(choice) = cancel.run_until_cancelled(chosen).await else {
                return;
            };
            let notice = match choice {
                Ok(Ok(Some(path))) => {
                    _ = this.update_in(cx, |_, window, cx| {
                        window.push_notification(
                            Notification::new()
                                .id::<AttachmentDownload>()
                                .message("Downloading the attachment from the server…")
                                .autohide(false)
                                .delivery(NotificationDelivery::InApp),
                            cx,
                        );
                    });
                    let download = cancel.clone();
                    let saved = runtime
                        .spawn(async move {
                            let bytes = access
                                .fetch_attachment(
                                    &store,
                                    &account,
                                    row.id,
                                    &part.section,
                                    &download,
                                )
                                .await?;
                            // Decoding already-fetched bytes can finish after the account retired.
                            if download.is_cancelled() {
                                return Err("Attachment download cancelled.".to_owned());
                            }
                            tokio::fs::write(path, bytes).await.map_err(|_| {
                                "The attachment could not be written there.".to_owned()
                            })
                        })
                        .await;
                    Some(match saved {
                        Ok(Ok(())) => "Attachment saved.".to_owned(),
                        Ok(Err(error)) => error,
                        Err(_) => "Saving the attachment was interrupted.".to_owned(),
                    })
                }
                Ok(Ok(None)) => None,
                _ => Some("The file chooser is unavailable. Nothing was saved.".to_owned()),
            };
            if !cancel.is_cancelled()
                && let Some(notice) = notice
            {
                _ = this.update_in(cx, |_, window, cx| {
                    window.push_notification(
                        Notification::new()
                            .id::<AttachmentDownload>()
                            .message(notice)
                            .delivery(NotificationDelivery::InApp),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// Saving is explicit and goes through the portal's chooser. Attachments are never
    /// opened automatically, and a sender-supplied name is only a suggestion.
    pub(super) fn save_attachment(&self, index: usize, window: &Window, cx: &Context<Self>) {
        let Some(message) = self.opened_message.clone() else {
            return;
        };
        let suggested = message.attachments.get(index).map_or_else(
            || "attachment".into(),
            mailstronaut_core::mime::Attachment::file_name,
        );
        let directory = directories::UserDirs::new()
            .and_then(|dirs| {
                dirs.download_dir()
                    .map(std::path::Path::to_path_buf)
                    .or_else(|| Some(dirs.home_dir().to_path_buf()))
            })
            .unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&directory, Some(&suggested));
        let runtime = self.runtime.clone();
        cx.spawn_in(window, async move |this, cx| {
            let notice = match chosen.await {
                Ok(Ok(Some(path))) => {
                    let saved = runtime
                        .spawn_blocking(move || {
                            let bytes = message
                                .attachment_bytes(index)
                                .map_err(|_| "This attachment could not be decoded.")?;
                            std::fs::write(path, bytes)
                                .map_err(|_| "The attachment could not be written there.")
                        })
                        .await;
                    match saved {
                        Ok(Ok(())) => Some("Attachment saved.".to_owned()),
                        Ok(Err(error)) => Some(error.to_owned()),
                        Err(_) => Some("Saving the attachment was interrupted.".to_owned()),
                    }
                }
                Ok(Ok(None)) => None,
                _ => Some("The file chooser is unavailable. Nothing was saved.".to_owned()),
            };
            if let Some(notice) = notice {
                _ = this.update_in(cx, |_, window, cx| say(notice, window, cx));
            }
        })
        .detach();
    }
}
