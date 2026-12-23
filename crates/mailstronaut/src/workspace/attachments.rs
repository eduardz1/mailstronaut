//! Saving the files of a message, and opening them in another application. A file is either kept
//! with its message, or `remote`: left on the server because of its size.

use core::future::Future;

use super::*;

/// Where files go when the user has not chosen a folder.
fn downloads() -> std::path::PathBuf {
    directories::UserDirs::new().map_or_else(std::path::PathBuf::new, |dirs| {
        dirs.download_dir()
            .unwrap_or_else(|| dirs.home_dir())
            .into()
    })
}

fn progress(message: &'static str, window: &mut Window, cx: &mut Context<Workspace>) {
    window.push_notification(
        Notification::new()
            .id::<ReaderNotice>()
            .message(message)
            .autohide(false)
            .delivery(NotificationDelivery::InApp),
        cx,
    );
}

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

    /// The name for a copy of a file, and its bytes, which are downloaded or decoded only once
    /// this is awaited.
    fn attachment(
        &self,
        index: usize,
        remote: bool,
        cancel: CancellationToken,
    ) -> Option<(
        String,
        impl Future<Output = Result<Vec<u8>, String>> + use<>,
    )> {
        let kept = (!remote).then(|| self.opened_message.clone()).flatten();
        let left = if remote {
            let part = self.opened_omitted.as_ref()?.attachments.get(index)?;
            let row = self.selected.as_ref()?;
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
                    .await;
            }
            tokio::task::spawn_blocking(move || {
                kept.and_then(|message| message.attachment_bytes(index).ok())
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
                        let bytes = bytes.await?;
                        // Another account may have taken the place of this one meanwhile.
                        if token.is_cancelled() {
                            return Err("Saving the attachment was interrupted.".to_owned());
                        }
                        tokio::fs::write(path, bytes)
                            .await
                            .map_err(|_| "The attachment could not be written there.".to_owned())
                    });
                    match saved.await {
                        Ok(Ok(())) => "Attachment saved.".to_owned(),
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
        if self.preview_cancel.is_some() || self.view != View::Inbox {
            return;
        }
        let cancel = self.account_lifetime.child_token();
        let Some((_, bytes)) = self.attachment(index, remote, cancel.clone()) else {
            return;
        };
        let (previews, token) = (self.previews.clone(), cancel.clone());
        let job = self.runtime.spawn(async move {
            previews
                .open(bytes.await?, &token)
                .await
                .map_err(str::to_owned)
        });
        let epoch = self.reading_generation;
        let revision = self.declaration.revision();
        self.preview_cancel = Some(cancel.clone());
        progress("Preparing the attachment…", window, cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if this.preview_cancel.is_none() || !cancel.is_cancelled() {
                    window.remove_notification::<ReaderNotice>(cx);
                }
                if cancel.is_cancelled()
                    || this.reading_generation != epoch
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
