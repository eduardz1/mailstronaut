//! The open message: its commands, sender, conversation, attachments and body.

use gpui::assets::IconName as AssetIcon;
use gpui::base::StyledExt as _;
use gpui::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _,
    attachment::{
        Attachment, AttachmentContent, AttachmentDescription, AttachmentGroup, AttachmentMedia,
        AttachmentTitle,
    },
    avatar::Avatar,
    button::{Button, ButtonVariants as _},
    description_list::DescriptionList,
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
    input::Textarea,
    label::Label,
    menu::{DropdownMenu as _, PopupMenuItem},
    toolbar::{Toolbar, ToolbarGroup},
};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_core::{
    mime::{Mailbox, Projection},
    reminders::When,
    reply::Kind,
    store::mailbox::FolderRole,
};
use mailstronaut_mail::imap::FlagChange;

use super::{ReaderMode, View, WebImages, Workspace};
use crate::mailbox::Row;

impl Workspace {
    pub(super) fn reader(&self, cx: &Context<Self>) -> AnyElement {
        let Some(row) = &self.selected else {
            return Empty::new()
                .size_full()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child("No message selected"))
                        .description(
                            EmptyDescription::new().child("Choose a message to read it here."),
                        ),
                )
                .into_any_element();
        };
        let muted = cx.theme().muted_foreground;
        div()
            .id("reader-pane")
            .size_full()
            .flex()
            .flex_col()
            .child(self.reader_toolbar(row, cx))
            .child(self.reader_header(row, cx))
            .child(self.thread_reader.clone())
            .when_some(self.opened_message.as_ref(), |view, message| {
                view.child(self.received_attachments(message, cx))
                    .child(self.remote_attachments(cx))
                    .child(self.analysis_notes(cx))
            })
            .when(!self.reader_notice.is_empty(), |view| {
                view.child(
                    Label::new(self.reader_notice.clone())
                        .px_6()
                        .py_2()
                        .text_sm()
                        .text_color(muted),
                )
            })
            .child(div().flex_1().min_h_0().map(|view| {
                if !self.body.is_empty() {
                    view.child(
                        Label::new(self.body.clone())
                            .px_6()
                            .py_4()
                            .text_color(muted),
                    )
                } else if self.reader_mode == ReaderMode::Html {
                    view.child(self.html_reader.clone())
                } else {
                    view.px_4().child(
                        Textarea::new(&self.text_reader)
                            .readonly(true)
                            .appearance(false)
                            .bordered(false)
                            .aria_label("Message text")
                            .accessibility_id("message-text")
                            .h_full()
                            .w_full(),
                    )
                }
            }))
            .into_any_element()
    }

    /// Whether the message can be shown formatted; otherwise `body` says why not.
    pub(super) fn has_page(&self) -> bool {
        self.demo
            || self.opened_message.as_ref().is_some_and(|message| {
                (message.html.is_some() || message.text.is_some())
                    && !message.status.encrypted_unsupported
            })
    }

    fn reader_header(&self, row: &Row, cx: &Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let zone = &self.list.read(cx).delegate().time_zone;
        let headers = self.opened_message.as_ref().map(|message| &message.headers);
        let address = headers
            .and_then(|headers| headers.from.first())
            .and_then(|from| from.address.clone())
            .filter(|address| *address != row.sender);
        let recipients = headers.map(|headers| recipients(&headers.to, &headers.cc));
        div()
            .flex_none()
            .px_6()
            .py_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Label::new(if row.subject.trim().is_empty() {
                    "(no subject)".to_owned()
                } else {
                    row.subject.clone()
                })
                .text_xl()
                .font_semibold(),
            )
            .child(
                div()
                    .mt_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(Avatar::new().small().name(row.sender.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap_2()
                                    .child(
                                        Label::new(row.sender.clone()).font_semibold().truncate(),
                                    )
                                    .when_some(address, |view, address| {
                                        view.child(
                                            Label::new(address)
                                                .flex_1()
                                                .min_w_0()
                                                .text_sm()
                                                .text_color(muted)
                                                .truncate(),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(
                                        Label::new(recipients.unwrap_or_default())
                                            .min_w_0()
                                            .text_color(muted)
                                            .truncate(),
                                    )
                                    .child(
                                        Button::new("message-details")
                                            .ghost()
                                            .xsmall()
                                            .icon(if self.headers_open {
                                                IconName::ChevronUp
                                            } else {
                                                IconName::ChevronDown
                                            })
                                            .accessibility_label("Message details")
                                            .tooltip("Message details")
                                            .disabled(self.opened_message.is_none())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.headers_open = !this.headers_open;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        Label::new(crate::mailbox::long_date(row.received_at, zone))
                            .flex_none()
                            .text_sm()
                            .text_color(muted),
                    ),
            )
            .when_some(
                self.opened_message.as_ref().filter(|_| self.headers_open),
                |view, message| view.child(Self::message_details(message, row, zone)),
            )
    }

    fn message_details(message: &Projection, row: &Row, zone: &str) -> impl IntoElement {
        let headers = &message.headers;
        let mut details = DescriptionList::new()
            .columns(1)
            .bordered(false)
            .item("From", crate::mailbox::addresses(&headers.from), 1)
            .item("To", crate::mailbox::addresses(&headers.to), 1);
        if !headers.cc.is_empty() {
            details = details.item("Cc", crate::mailbox::addresses(&headers.cc), 1);
        }
        if !headers.reply_to.is_empty() && headers.reply_to != headers.from {
            details = details.item("Reply to", crate::mailbox::addresses(&headers.reply_to), 1);
        }
        if let Some(date) = headers.date {
            details = details.item("Sent", crate::mailbox::date(date, zone), 1);
        }
        div()
            .id("message-details-scroll")
            .max_h(px(180.))
            .overflow_y_scroll()
            .mt_3()
            .child(
                details
                    .item("Received", crate::mailbox::date(row.received_at, zone), 1)
                    .item("Account", row.account.clone(), 1),
            )
    }

    fn received_attachments(&self, message: &Projection, cx: &Context<Self>) -> impl IntoElement {
        let listed = message.listed_attachments();
        let busy = self.preview_cancel.is_some();
        div().flex_none().when(!listed.is_empty(), |view| {
            view.px_6().py_3().child(
                AttachmentGroup::new("received-attachments")
                    .with_edge_fade(cx.theme().background)
                    .children(listed.into_iter().map(|(index, part)| {
                        let name = part.file_name();
                        Attachment::new()
                            .media(AttachmentMedia::new().child(AssetIcon::FileText))
                            .id(("received-attachment", index))
                            .w(px(280.))
                            .actions(Self::attachment_actions(index, false, &name, busy, cx))
                            .content(
                                AttachmentContent::new()
                                    .title(AttachmentTitle::new(name))
                                    .description(AttachmentDescription::new(
                                        crate::composer::size_label(part.decoded_size),
                                    )),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_attachment(index, false, window, cx);
                            }))
                    })),
            )
        })
    }

    /// Attachments of a message too large to keep are listed like any others, and
    /// downloaded from the server only when opened or saved.
    fn remote_attachments(&self, cx: &Context<Self>) -> impl IntoElement {
        let busy = self.preview_cancel.is_some();
        div()
            .flex_none()
            .when_some(self.opened_omitted.as_ref(), |view, omitted| {
                view.px_6()
                    .py_3()
                    .child(
                        Label::new(format!(
                            "This message is {}. Its attachments stay on the server until you open or save them.",
                            crate::composer::size_label(
                                usize::try_from(omitted.size).unwrap_or(usize::MAX)
                            )
                        ))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .mb_2(),
                    )
                    .when(!omitted.attachments.is_empty(), |view| {
                        view.child(AttachmentGroup::new("remote-attachments").with_edge_fade(cx.theme().background).children(
                            omitted.attachments.iter().enumerate().map(|(index, part)| {
                                let name = part.name.clone().unwrap_or_else(|| "Attachment".into());
                                let size = usize::try_from(part.size).unwrap_or(usize::MAX);
                                Attachment::new()
                                    .media(AttachmentMedia::new().child(AssetIcon::FileText))
                                    .id(("remote-attachment", index))
                                    .w(px(280.))
                                    .actions(Self::attachment_actions(index, true, &name, busy, cx))
                                    .content(
                                        AttachmentContent::new()
                                            .title(AttachmentTitle::new(name))
                                            .description(AttachmentDescription::new(format!(
                                                "On the server · about {}",
                                                crate::composer::size_label(size)
                                            ))),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_attachment(index, true, window, cx);
                                    }))
                            }),
                        ))
                    })
            })
    }

    /// Why this message was flagged, and each date found with the words it came from. Mail
    /// is untrusted, so the quote is shown as plain text and only ever as a quote.
    fn analysis_notes(&self, cx: &Context<Self>) -> impl IntoElement {
        let notes: Vec<String> = self
            .opened_analysis
            .as_ref()
            .filter(|_| self.corrected_deadline.is_none())
            .map_or_else(Vec::new, |analysis| {
                crate::mail_priority::explanation(analysis)
                    .into_iter()
                    .chain(crate::mail_priority::deadline_notes(analysis))
                    .collect()
            });
        let controls = self.deadline_controls(cx);
        div()
            .flex_none()
            .when(!notes.is_empty() || controls.is_some(), |view| {
                view.mx_6()
                    .my_3()
                    .px_4()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().muted)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .children(notes.into_iter().enumerate().map(|(index, note)| {
                                Label::new(note).id(("analysis-note", index)).text_sm()
                            })),
                    )
                    .children(controls)
            })
    }

    fn command(
        &self,
        id: &'static str,
        icon: AssetIcon,
        name: &'static str,
        hint: &'static str,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(id)
            .ghost()
            .icon(icon)
            .accessibility_label(name)
            .tooltip(hint)
            .disabled(self.demo)
            .on_click(cx.listener(move |this, _, window, cx| run(this, window, cx)))
    }

    fn star_control(&self, starred: bool, cx: &Context<Self>) -> Button {
        Button::new("toggle-star")
            .ghost()
            .map(|button| {
                if starred {
                    button.icon(
                        gpui::component::Icon::new(IconName::StarFill)
                            .text_color(cx.theme().warning),
                    )
                } else {
                    button.icon(AssetIcon::Star)
                }
            })
            .accessibility_label(if starred { "Unstar" } else { "Star" })
            .tooltip(if starred {
                "Unstar · Alt+S"
            } else {
                "Star · Alt+S"
            })
            .disabled(self.demo)
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_flag(FlagChange::Starred, window, cx);
            }))
    }

    fn state_controls(&self, row: &Row, cx: &Context<Self>) -> ToolbarGroup {
        let flag = |change: FlagChange| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.toggle_flag(change, window, cx);
            }
        };
        ToolbarGroup::new("message-state")
            .label("Message state")
            .with_size(gpui::component::Size::Medium)
            .content(self.remind_control(row, cx))
            .child(if row.seen {
                self.command(
                    "toggle-read",
                    AssetIcon::Mail,
                    "Mark unread",
                    "Mark unread · Alt+U",
                    flag(FlagChange::Seen),
                    cx,
                )
            } else {
                self.command(
                    "toggle-read",
                    AssetIcon::MailOpen,
                    "Mark read",
                    "Mark read · Alt+U",
                    flag(FlagChange::Seen),
                    cx,
                )
            })
            .child(self.star_control(row.starred, cx))
    }

    fn reader_toolbar(&self, row: &Row, cx: &Context<Self>) -> impl IntoElement {
        let unavailable = self.opened_message.is_none() || self.demo;
        let respond = |kind: Kind| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.respond(kind, window, cx);
            }
        };
        let relocate = |role: FolderRole| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.move_to_role(role, window, cx);
            }
        };
        Toolbar::new("message-actions")
            .flex_none()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .content(
                ToolbarGroup::new("message-respond")
                    .label("Respond")
                    .with_size(gpui::component::Size::Medium)
                    .child(
                        self.command(
                            "reply",
                            AssetIcon::Reply,
                            "Reply",
                            "Reply · Alt+R",
                            respond(Kind::Reply),
                            cx,
                        )
                        .disabled(unavailable),
                    )
                    .child(
                        self.command(
                            "reply-all",
                            AssetIcon::ReplyAll,
                            "Reply all",
                            "Reply all · Alt+A",
                            respond(Kind::ReplyAll),
                            cx,
                        )
                        .disabled(unavailable),
                    )
                    .child(
                        self.command(
                            "forward",
                            AssetIcon::Forward,
                            "Forward",
                            "Forward · Alt+F",
                            respond(Kind::Forward),
                            cx,
                        )
                        .disabled(unavailable),
                    ),
            )
            .content(
                ToolbarGroup::new("message-move")
                    .label("Move")
                    .with_size(gpui::component::Size::Medium)
                    .child(self.command(
                        "archive",
                        AssetIcon::Archive,
                        "Archive",
                        "Archive the conversation · Alt+E",
                        relocate(FolderRole::Archive),
                        cx,
                    ))
                    .child(self.command(
                        "trash",
                        AssetIcon::Trash,
                        "Trash",
                        "Move the conversation to Trash · Alt+D",
                        relocate(FolderRole::Trash),
                        cx,
                    ))
                    .content(self.move_picker_control()),
            )
            .content(self.state_controls(row, cx))
            .content(div().flex_1())
            .content(
                ToolbarGroup::new("message-more")
                    .label("More")
                    .with_size(gpui::component::Size::Medium)
                    .content(self.web_images_button(cx))
                    .content(self.link_menu(cx))
                    .content(self.more_menu(cx)),
            )
    }

    fn remind_control(&self, row: &Row, cx: &Context<Self>) -> impl IntoElement {
        let workspace = cx.entity().downgrade();
        let scheduled = self.reminders.read(cx).is_scheduled(&row.account, row.id);
        let name = if scheduled {
            "Reminder set"
        } else {
            "Remind me"
        };
        Button::new("remind-me")
            .ghost()
            .icon(if scheduled {
                AssetIcon::AlarmClockCheck
            } else {
                AssetIcon::AlarmClock
            })
            .selected(scheduled)
            .accessibility_label(name)
            .tooltip(name)
            .disabled(self.demo)
            .dropdown_menu(move |menu, _, _| {
                let preset = |menu: gpui::component::menu::PopupMenu,
                              label: &'static str,
                              when: When| {
                    let workspace = workspace.clone();
                    menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        _ = workspace.update(cx, |this, cx| this.remind_open(&when, window, cx));
                    }))
                };
                let menu = preset(menu, "In one hour", When::Hour);
                let menu = preset(menu, "This evening", When::Evening);
                let menu = preset(menu, "Tomorrow morning", When::Tomorrow);
                let workspace = workspace.clone();
                menu.item(
                    PopupMenuItem::new("Pick a time…").on_click(move |_, window, cx| {
                        _ = workspace.update(cx, |this, cx| {
                            if let Some(row) = &this.selected {
                                let (account, id) = (row.account.clone(), row.id);
                                this.reminders.update(cx, |reminders, cx| {
                                    reminders.ask_custom(account, id, window, cx);
                                });
                            }
                        });
                    }),
                )
            })
    }

    /// Commands few people need often enough for a button of their own.
    fn more_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        let workspace = cx.entity().downgrade();
        let plain = self.reader_mode == ReaderMode::Text;
        let formatted = self.has_page();
        Button::new("message-more-menu")
            .ghost()
            .icon(AssetIcon::Ellipsis)
            .accessibility_label("More")
            .tooltip("More")
            .disabled(!formatted)
            .dropdown_menu(move |menu, _, _| {
                let workspace = workspace.clone();
                menu.item(
                    PopupMenuItem::new("View as plain text")
                        .checked(plain)
                        .on_click(move |_, window, cx| {
                            _ = workspace.update(cx, |this, cx| {
                                if plain {
                                    this.present_html(cx);
                                } else {
                                    this.focus_reader(window, cx);
                                }
                            });
                        }),
                )
            })
    }

    /// Shown only for a message with images that were left out.
    fn web_images_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let loading = matches!(self.web_images, WebImages::Loading(_));
        let offered = self.reader_mode == ReaderMode::Html
            && !self.demo
            && !matches!(self.web_images, WebImages::Loaded(_))
            && !self.html_reader.read(cx).web_images().is_empty();
        div().when(offered, |view| {
            view.child(
                Button::new("load-web-images")
                    .outline()
                    .small()
                    .label(if loading {
                        "Loading images…"
                    } else {
                        "Load images"
                    })
                    .tooltip("The sender may notice that you opened this message")
                    .disabled(loading)
                    .on_click(cx.listener(|this, _, window, cx| this.load_web_images(window, cx))),
            )
        })
    }

    fn link_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        let links = self.html_reader.read(cx).links();
        let epoch = self.reading_generation;
        let workspace = cx.entity().downgrade();
        let restore_focus = workspace.clone();
        Button::new("reader-web-links")
            .ghost()
            .icon(AssetIcon::Link)
            .accessibility_label("Links in this message")
            .tooltip("Links in this message · Ctrl+Shift+L")
            .track_focus(&self.link_focus)
            .disabled(
                links.is_empty()
                    || self.reader_mode != ReaderMode::Html
                    || self.link_cancel.is_some(),
            )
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
                                && this.view == View::Inbox
                                && this.reader_mode == ReaderMode::Html
                                && this.link_cancel.is_none()
                            {
                                window.focus(&this.link_focus, cx);
                            }
                        });
                    });
                }
            })
    }
}

/// Who a message went to, in the few words that fit beside its sender.
fn recipients(to: &[Mailbox], cc: &[Mailbox]) -> String {
    let mut people = to.iter().chain(cc).filter_map(|mailbox| {
        mailbox
            .name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .or(mailbox.address.as_deref())
    });
    let shown: Vec<_> = people.by_ref().take(3).collect();
    let rest = people.count();
    match (shown.is_empty(), rest) {
        (true, _) => String::new(),
        (false, 0) => format!("to {}", shown.join(", ")),
        (false, 1) => format!("to {} and 1 other", shown.join(", ")),
        (false, rest) => format!("to {} and {rest} others", shown.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::recipients;

    #[test]
    fn a_long_recipient_list_becomes_a_few_names_and_a_count() {
        let raw = b"To: Ada <ada@example.test>, bob@example.test, Cy <cy@example.test>\r\nCc: Di <di@example.test>, Ed <ed@example.test>\r\n\r\nHi";
        let headers = mailstronaut_core::mime::project(raw).expect("mail").headers;
        assert_eq!(
            recipients(&headers.to, &headers.cc),
            "to Ada, bob@example.test, Cy and 2 others"
        );
        assert_eq!(recipients(&headers.to[..1], &[]), "to Ada");
        assert_eq!(recipients(&[], &[]), "");
    }
}
