//! Files that go with a message.

use gpui::assets::IconName;
use gpui::component::{
    ActiveTheme as _,
    attachment::{
        Attachment, AttachmentContent, AttachmentDescription, AttachmentGroup, AttachmentMedia,
        AttachmentTitle,
    },
};
use gpui::{
    Context, IntoElement, ParentElement as _, PathPromptOptions, SharedString, Window,
    prelude::FluentBuilder as _,
};
use mailstronaut_core::{attachments::read_files, store::drafts::Draft};
use mailstronaut_mail::compose;

use super::{Activity, Composer, draft::save_snapshot};

pub(super) fn missing_files(left_out: usize, on_server: usize) -> Option<String> {
    let files = |count| match count {
        1 => "1 file".to_owned(),
        count => format!("{count} files"),
    };
    match (left_out, on_server) {
        (0, 0) => None,
        (0, count) => Some(format!(
            "{} of the original message stayed on the server because the message is very large. Save what you need from it and attach that here.",
            files(count)
        )),
        (count, _) => Some(format!(
            "{} of the original message could not be attached. A message can hold {} files and {} MiB.",
            files(count),
            compose::MAX_ATTACHMENTS,
            compose::MAX_ATTACHMENT_BYTES / (1024 * 1024)
        )),
    }
}

pub fn size_label(bytes: usize) -> String {
    const KIB: usize = 1024;
    if bytes < KIB {
        format!("{bytes} B")
    } else if bytes < KIB * KIB {
        format!("{} KiB", bytes.div_ceil(KIB))
    } else {
        let tenths = bytes * 10 / (KIB * KIB);
        format!("{}.{} MiB", tenths / 10, tenths % 10)
    }
}

impl Composer {
    pub(super) fn attach(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(draft) = self.draft.clone() else {
            return;
        };
        let used: usize = draft.attachments.iter().map(|file| file.bytes).sum();
        let remaining = compose::MAX_ATTACHMENT_BYTES.saturating_sub(used);
        if draft.attachments.len() >= compose::MAX_ATTACHMENTS {
            self.error = Some(
                format!(
                    "A message can have at most {} attachments.",
                    compose::MAX_ATTACHMENTS
                )
                .into(),
            );
            cx.notify();
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        self.autosave.cancel();
        // A portal can stay open indefinitely. Save the pending edit while the
        // chooser is open and order the attachment transaction after that write.
        let unsaved = (draft.revision > self.saved_revision).then(|| draft.clone());
        let pending = unsaved.map(|draft| {
            let store = store.clone();
            self.runtime
                .spawn(async move { save_snapshot(&store, draft).await })
        });
        self.activity = Activity::Attaching;
        self.error = None;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        let runtime = self.runtime.clone();
        let declaration = self.declaration.clone();
        cx.spawn_in(window, async move |this, cx| {
            let Some(selection) = declaration.run_until_cancelled(paths).await else {
                return;
            };
            let active = declaration.clone();
            let job = runtime.spawn(async move {
                if let Some(pending) = pending {
                    pending
                        .await
                        .map_err(|_| "Saving the draft was interrupted.")?
                        .map_err(|error| error.to_string())?;
                }
                let paths = match selection {
                    Ok(Ok(Some(paths))) => paths,
                    Ok(Ok(None)) => return Ok(draft),
                    _ => {
                        return Err("The file chooser is unavailable. Nothing was attached.".into());
                    }
                };
                let files = tokio::task::spawn_blocking(move || read_files(paths, remaining))
                    .await
                    .map_err(|_| "Importing the files was interrupted.".to_owned())??;
                if files.is_empty() {
                    return Ok(draft);
                }
                if active.is_cancelled() {
                    return Err("The draft's account configuration changed.".into());
                }
                store
                    .ensure_account(draft.account.clone())
                    .await
                    .map_err(|e| e.to_string())?;
                store
                    .add_attachments(draft, files)
                    .await
                    .map_err(|e| e.to_string())
            });
            let result = job.await;
            _ = this.update_in(cx, |this, _, cx| {
                if declaration.is_cancelled() {
                    return;
                }
                this.activity = Activity::Idle;
                this.apply_attachments(result, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn remove_attachment(&mut self, id: String, window: &Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let (Some(store), Some(draft)) = (self.store.clone(), self.draft.clone()) else {
            return;
        };
        self.autosave.cancel();
        self.activity = Activity::Attaching;
        let declaration = self.declaration.clone();
        let job = self.runtime.spawn(async move {
            store
                .remove_attachment(draft, id)
                .await
                .map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, _, cx| {
                if declaration.is_cancelled() {
                    return;
                }
                this.activity = Activity::Idle;
                this.apply_attachments(result, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_attachments(
        &mut self,
        result: Result<Result<Draft, String>, tokio::task::JoinError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(Ok(draft)) => {
                self.saved_revision = draft.revision;
                self.draft = Some(draft);
                self.status = "Saved locally.".into();
            }
            Ok(Err(error)) => self.error = Some(error.into()),
            Err(_) => self.error = Some("Importing the files was interrupted.".into()),
        }
        cx.notify();
    }

    pub(super) fn attachments(&self, draft: &Draft, cx: &Context<Self>) -> impl IntoElement {
        let busy = self.busy();
        AttachmentGroup::new("draft-attachments")
            .with_edge_fade(cx.theme().background)
            .children(draft.attachments.iter().map(|file| {
                let id = file.id.clone();
                Attachment::new()
                    .media(AttachmentMedia::new().child(IconName::FileText))
                    .id(SharedString::from(format!("attachment-{}", file.id)))
                    .content(
                        AttachmentContent::new()
                            .title(AttachmentTitle::new(file.name.clone()))
                            .description(AttachmentDescription::new(size_label(file.bytes))),
                    )
                    .when(!busy, |attachment| {
                        attachment.on_remove(cx.listener(move |this, _, window, cx| {
                            this.remove_attachment(id.clone(), window, cx);
                        }))
                    })
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{missing_files, size_label};

    #[test]
    fn a_forward_says_which_files_it_could_not_bring() {
        assert_eq!(missing_files(0, 0), None);
        let too_many = missing_files(2, 0).expect("left out");
        assert!(too_many.starts_with("2 files of the original") && too_many.contains("20 MiB"));
        let remote = missing_files(0, 1).expect("on the server");
        assert!(remote.starts_with("1 file of the original message stayed on the server"));
    }

    #[test]
    fn attachment_sizes_read_naturally_at_each_unit_boundary() {
        assert_eq!(size_label(0), "0 B");
        assert_eq!(size_label(1023), "1023 B");
        assert_eq!(size_label(1024), "1 KiB");
        assert_eq!(size_label(1025), "2 KiB");
        assert_eq!(size_label(5 * 1024 * 1024), "5.0 MiB");
    }
}
