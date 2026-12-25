//! Saving the files of a message, and opening them in another application. A file is either kept
//! with its message, or `remote`: left on the server because of its size.

use core::future::Future;

use super::*;
use crate::notices::{progress, quiet, say};

/// Where files go when the user has not chosen a folder.
fn downloads() -> std::path::PathBuf {
    directories::UserDirs::new().map_or_else(std::path::PathBuf::new, |dirs| {
        dirs.download_dir()
            .unwrap_or_else(|| dirs.home_dir())
            .into()
    })
}

/// The bytes of a file, and whether it is whole.
type File = (Vec<u8>, bool);

impl Workspace {
    pub(super) fn attachment_actions(
        index: usize,
        remote: bool,
        name: &str,
        busy: bool,
        cx: &Context<Self>,
    ) -> AttachmentActions {
        let kind = if remote { "remote" } else { "kept" };
        AttachmentActions::new()
            .child(
                Button::new((gpui::ElementId::from(("save-attachment", index)), kind))
                    .ghost()
                    .icon(AssetIcon::Download)
                    .tooltip("Save a copy")
                    .disabled(busy)
                    .accessibility_label(format!("Save {name}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.save_attachment(index, remote, window, cx);
                    })),
            )
            .child(
                Button::new((gpui::ElementId::from(("open-attachment", index)), kind))
                    .ghost()
                    .icon(AssetIcon::ExternalLink)
                    .tooltip("Open with…")
                    .disabled(busy)
                    .accessibility_label(format!("Open {name}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_attachment(index, remote, window, cx);
                    })),
            )
    }

    /// The name for a copy of a file, and its bytes and whether it is whole, which are downloaded
    /// or decoded only once this is awaited.
    fn attachment(
        &self,
        index: usize,
        remote: bool,
        cancel: CancellationToken,
    ) -> Option<(String, impl Future<Output = Result<File, String>> + use<>)> {
        let kept = (!remote).then(|| self.open.message.clone()).flatten();
        let left = if remote {
            let part = self.open.omitted.as_ref()?.attachments.get(index)?;
            let row = self.open.row.as_ref()?;
            let account = self.declaration.active()?.account(&row.account)?;
            Some((part.clone(), account.clone(), row.id, self.handle()?))
        } else {
            None
        };
        let name = match (&kept, &left) {
            (Some(message), _) => message.attachments.get(index)?.file_name(),
            (_, Some((part, ..))) => part.file_name(),
            _ => return None,
        };
        let access = self.account_access.clone();
        Some((name, async move {
            if let Some((part, account, id, store)) = left {
                return access
                    .fetch_attachment(&store, &account, id, &part.section, &cancel)
                    .await
                    .map(|bytes| (bytes, true));
            }
            tokio::task::spawn_blocking(move || {
                kept.and_then(|message| message.attachment_file(index).ok())
            })
            .await
            .ok()
            .flatten()
            .ok_or_else(|| "This attachment could not be decoded.".into())
        }))
    }

    /// The chooser comes first, so that nothing is downloaded for a save that is cancelled. The
    /// name which the sender gave is only a suggestion.
    fn save_attachment(&self, index: usize, remote: bool, window: &Window, cx: &Context<Self>) {
        let cancel = self.account_lifetime.child_token();
        let Some((name, bytes)) = self.attachment(index, remote, cancel.clone()) else {
            return;
        };
        let chosen = cx.prompt_for_new_path(&downloads(), Some(&name));
        let runtime = self.runtime.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Some(choice) = cancel.run_until_cancelled(chosen).await else {
                return;
            };
            let notice = match choice {
                Ok(Ok(Some(path))) => {
                    if remote {
                        _ = this.update_in(cx, |_, window, cx| {
                            progress("Downloading the attachment…", window, cx);
                        });
                    }
                    let token = cancel.clone();
                    let saved = runtime.spawn(async move {
                        let (bytes, whole) = bytes.await?;
                        // Another account may have taken the place of this one meanwhile.
                        if token.is_cancelled() {
                            return Err("Saving the attachment was interrupted.".to_owned());
                        }
                        tokio::fs::write(path, bytes)
                            .await
                            .map_err(|_| "The attachment could not be written there.".to_owned())?;
                        Ok(whole)
                    });
                    match saved.await {
                        Ok(Ok(true)) => "Attachment saved.".to_owned(),
                        Ok(Ok(false)) => {
                            "Attachment saved. It was damaged on its way here and may not open."
                                .to_owned()
                        }
                        Ok(Err(error)) => error,
                        Err(_) => "Saving the attachment was interrupted.".to_owned(),
                    }
                }
                Ok(Ok(None)) => return,
                _ => "The file chooser is unavailable. Nothing was saved.".to_owned(),
            };
            if !cancel.is_cancelled() {
                _ = this.update_in(cx, |_, window, cx| say(notice, window, cx));
            }
        })
        .detach();
    }

    pub(super) fn open_attachment(
        &mut self,
        index: usize,
        remote: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preview_cancel.is_some() || self.view != View::Mail {
            return;
        }
        let cancel = self.account_lifetime.child_token();
        let Some((_, bytes)) = self.attachment(index, remote, cancel.clone()) else {
            return;
        };
        let (previews, token) = (self.previews.clone(), cancel.clone());
        let job = self.runtime.spawn(async move {
            previews
                .open(bytes.await?.0, &token)
                .await
                .map_err(str::to_owned)
        });
        let epoch = self.open.generation;
        let revision = self.declaration.revision();
        self.preview_cancel = Some(cancel.clone());
        progress("Preparing the attachment…", window, cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if this.preview_cancel.is_none() || !cancel.is_cancelled() {
                    quiet(window, cx);
                }
                if cancel.is_cancelled()
                    || this.open.generation != epoch
                    || this.declaration.revision() != revision
                {
                    return;
                }
                this.preview_cancel = None;
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => say(error, window, cx),
                    Err(_) => say("Opening the attachment was interrupted.", window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
