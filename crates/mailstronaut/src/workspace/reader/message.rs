//! One message of a conversation: its header, its body and its files.

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    attachment::{
        Attachment, AttachmentContent, AttachmentDescription, AttachmentGroup, AttachmentMedia,
        AttachmentTitle,
    },
    button::{Button, ButtonVariants as _},
    input::Textarea,
    label::Label,
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_core::mime::Projection;

use super::{
    super::{ReaderMode, View, WebImages, Workspace},
    notice,
};

/// One file. In a narrow column its name needs the room of the picture.
fn file(narrow: bool) -> Attachment {
    if narrow {
        Attachment::new()
    } else {
        Attachment::new().media(AttachmentMedia::new().child(AssetIcon::FileText))
    }
}

impl Workspace {
    /// The text of the open message.
    pub(super) fn letter(&self, cx: &Context<Self>) -> gpui::Div {
        let muted = cx.theme().muted_foreground;
        let quote = (self.reader_mode == ReaderMode::Html)
            .then(|| self.html_reader.read(cx).quote())
            .flatten();
        div()
            .w_full()
            .pb_2()
            .map(|view| {
                if !self.body.is_empty() {
                    view.child(
                        Label::new(self.body.clone())
                            .px_6()
                            .py_4()
                            .text_color(muted),
                    )
                } else if self.reader_mode == ReaderMode::Html {
                    // The page is a picture. This is what a screen reader says of it.
                    view.child(
                        div()
                            .id("message-page")
                            .role(Role::Document)
                            .aria_label(self.text_reader.read(cx).value())
                            .child(self.html_reader.clone()),
                    )
                } else {
                    // Plain text scrolls by itself, inside most of the window.
                    let height = (self.page.bounds().size.height - px(140.)).max(px(240.));
                    view.child(
                        div().px_4().h(height).child(
                            Textarea::new(&self.text_reader)
                                .readonly(true)
                                .appearance(false)
                                .bordered(false)
                                .aria_label("Message text")
                                .accessibility_id("message-text")
                                .h_full()
                                .w_full(),
                        ),
                    )
                }
            })
            .when_some(quote, |view, shown| {
                let name = if shown {
                    "Hide the quoted messages"
                } else {
                    "Show the quoted messages"
                };
                view.child(
                    div().px_6().pb_4().child(
                        Button::new("toggle-quote")
                            .outline()
                            .xsmall()
                            .icon(AssetIcon::Ellipsis)
                            .selected(shown)
                            .accessibility_label(name)
                            .tooltip(name)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.html_reader
                                    .update(cx, crate::html_reader::HtmlReader::toggle_quote);
                                cx.notify();
                            })),
                    ),
                )
            })
    }

    /// Files side by side, or below each other in a narrow column.
    fn files(id: &'static str, narrow: bool, files: Vec<Attachment>, cx: &App) -> AnyElement {
        if narrow {
            return div()
                .flex()
                .flex_col()
                .gap_2()
                .children(files.into_iter().map(Styled::w_full))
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
        narrow: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        // The data of a meeting shown above is no file to anybody, unless the sender named it.
        let shown = self.meeting.as_ref().map(|meeting| meeting.attachment);
        let mut listed = message.listed_attachments();
        listed.retain(|(index, part)| Some(*index) != shown || part.name.is_some());
        let busy = self.preview_cancel.is_some();
        let files: Vec<_> = listed
            .into_iter()
            .map(|(index, part)| {
                let name = part.file_name();
                file(narrow)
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
            })
            .collect();
        (!files.is_empty()).then(|| Self::files("received-attachments", narrow, files, cx))
    }

    /// Attachments of a message too large to keep are listed like any others, and
    /// downloaded from the server only when opened or saved.
    pub(super) fn remote_attachments(
        &self,
        narrow: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let omitted = self.opened_omitted.as_ref()?;
        let busy = self.preview_cancel.is_some();
        let label = |size: u64| {
            crate::composer::files::size_label(usize::try_from(size).unwrap_or(usize::MAX))
        };
        let files: Vec<_> = omitted
            .attachments
            .iter()
            .enumerate()
            .map(|(index, part)| {
                let name = part.file_name();
                file(narrow)
                    .id(("remote-attachment", index))
                    .actions(Self::attachment_actions(index, true, &name, busy, cx))
                    .content(
                        AttachmentContent::new()
                            .title(AttachmentTitle::new(name))
                            .description(AttachmentDescription::new(format!(
                                "On the server · about {}",
                                label(part.size)
                            ))),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_attachment(index, true, window, cx);
                    }))
            })
            .collect();
        let note = format!(
            "This message is {}. Its attachments stay on the server until you open or save them.",
            label(omitted.size.into())
        );
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    Label::new(note)
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
                .when(!files.is_empty(), |view| {
                    view.child(Self::files("remote-attachments", narrow, files, cx))
                })
                .into_any_element(),
        )
    }

    /// Shown only for a message with images that were left out.
    pub(super) fn web_images_line(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let loading = matches!(self.web_images, WebImages::Loading(_));
        let offered = self.reader_mode == ReaderMode::Html
            && !self.demo
            && !matches!(self.web_images, WebImages::Loaded(_))
            && !self.html_reader.read(cx).web_images().is_empty();
        offered.then(|| {
            notice(
                AssetIcon::Image,
                cx.theme().muted_foreground,
                cx.theme().muted,
                Label::new("Pictures from the web were left out.")
                    .id("web-images")
                    .text_sm(),
                div().child(
                    Button::new("load-web-images")
                        .ghost()
                        .small()
                        .label(if loading {
                            "Loading images…"
                        } else {
                            "Load images"
                        })
                        .tooltip("The sender may notice that you opened this message")
                        .disabled(loading)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.load_web_images(window, cx)),
                        ),
                ),
            )
        })
    }

    pub(super) fn link_menu(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let links = self.html_reader.read(cx).links();
        if links.is_empty() || self.reader_mode != ReaderMode::Html {
            return None;
        }
        let epoch = self.reading_generation;
        let workspace = cx.entity().downgrade();
        let restore_focus = workspace.clone();
        let menu = Button::new("reader-web-links")
            .ghost()
            .icon(AssetIcon::Link)
            .accessibility_label("Links in this message")
            .tooltip("Links in this message · Ctrl+Shift+L")
            .track_focus(&self.link_focus)
            .disabled(self.link_cancel.is_some())
            .dropdown_menu(move |mut menu, _, _| {
                for link in links.iter() {
                    let workspace = workspace.clone();
                    let target = link.clone();
                    menu = menu.item(PopupMenuItem::new(link.as_str().to_owned()).on_click(
                        move |_, window, cx| {
                            _ = workspace.update(cx, |this, cx| {
                                this.open_link(epoch, target.clone(), window, cx);
                            });
                        },
                    ));
                }
                menu.max_w(px(520.)).scrollable(true)
            })
            .on_open_change(move |open, window, cx| {
                if !open {
                    let workspace = restore_focus.clone();
                    // This pin restores a context-only trigger handle. Restore
                    // the Button's public focus handle after menu dismissal.
                    window.defer(cx, move |window, cx| {
                        _ = workspace.update(cx, |this, cx| {
                            if epoch == this.reading_generation
                                && this.view == View::Mail
                                && this.reader_mode == ReaderMode::Html
                                && this.link_cancel.is_none()
                            {
                                window.focus(&this.link_focus, cx);
                            }
                        });
                    });
                }
            });
        Some(menu)
    }
}
