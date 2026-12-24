//! The files of the open message.

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    ActiveTheme as _,
    attachment::{
        Attachment, AttachmentContent, AttachmentDescription, AttachmentGroup, AttachmentMedia,
        AttachmentTitle,
    },
    label::Label,
};
use gpui::{
    Context, IntoElement as _, ParentElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_core::mime::Projection;

use super::super::Workspace;

impl Workspace {
    /// Files in a row above the text, or one below the other beside it.
    fn files(
        id: &'static str,
        files: Vec<Attachment>,
        beside: bool,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        if beside {
            let files = files.into_iter().map(Styled::w_full);
            return div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_2()
                .children(files)
                .into_any_element();
        }
        AttachmentGroup::new(id)
            .with_edge_fade(cx.theme().background)
            .children(files.into_iter().map(|file| file.w(px(280.))))
            .into_any_element()
    }

    pub(super) fn received_attachments(
        &self,
        message: &Projection,
        beside: bool,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        // The data of a meeting shown above is no file to anybody, unless the sender named it.
        let shown = self.meeting.as_ref().map(|meeting| meeting.attachment);
        let mut listed = message.listed_attachments();
        listed.retain(|(index, part)| Some(*index) != shown || part.name.is_some());
        if listed.is_empty() {
            return None;
        }
        let busy = self.preview_cancel.is_some();
        let files = listed.into_iter().map(|(index, part)| {
            let name = part.file_name();
            Attachment::new()
                .media(AttachmentMedia::new().child(AssetIcon::FileText))
                .id(("received-attachment", index))
                .actions(Self::attachment_actions(index, false, &name, busy, cx))
                .content(
                    AttachmentContent::new()
                        .title(AttachmentTitle::new(name))
                        .description(AttachmentDescription::new(
                            crate::composer::files::size_label(part.decoded_size),
                        )),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_attachment(index, false, window, cx);
                }))
        });
        Some(Self::files(
            "received-attachments",
            files.collect(),
            beside,
            cx,
        ))
    }

    /// Attachments of a message too large to keep are listed like any others, and
    /// downloaded from the server only when opened or saved.
    pub(super) fn remote_attachments(
        &self,
        beside: bool,
        cx: &Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let busy = self.preview_cancel.is_some();
        let omitted = self.opened_omitted.as_ref()?;
        let files = omitted.attachments.iter().enumerate().map(|(index, part)| {
            let name = part.file_name();
            let size = usize::try_from(part.size).unwrap_or(usize::MAX);
            Attachment::new()
                .media(AttachmentMedia::new().child(AssetIcon::FileText))
                .id(("remote-attachment", index))
                .actions(Self::attachment_actions(index, true, &name, busy, cx))
                .content(
                    AttachmentContent::new()
                        .title(AttachmentTitle::new(name))
                        .description(AttachmentDescription::new(format!(
                            "On the server · about {}",
                            crate::composer::files::size_label(size)
                        ))),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_attachment(index, true, window, cx);
                }))
        });
        let size = usize::try_from(omitted.size).unwrap_or(usize::MAX);
        Some(
            div()
                .flex_none()
                .child(
                    Label::new(format!(
                        "This message is {}. Its attachments stay on the server until you open or save them.",
                        crate::composer::files::size_label(size)
                    ))
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
                )
                .when(!omitted.attachments.is_empty(), |view| {
                    let files = Self::files("remote-attachments", files.collect(), beside, cx);
                    view.child(div().pt_2().child(files))
                })
                .into_any_element(),
        )
    }
}
