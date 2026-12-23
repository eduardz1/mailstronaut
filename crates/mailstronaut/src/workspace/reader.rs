//! The open message: its commands, sender, conversation, attachments and body.

use gpui::assets::IconName as AssetIcon;
use gpui::base::StyledExt as _;
use gpui::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _,
    attachment::{
        Attachment, AttachmentContent, AttachmentDescription, AttachmentGroup, AttachmentMedia,
        AttachmentTitle,
    },
    button::{Button, ButtonVariants as _},
    description_list::DescriptionList,
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
    input::Textarea,
    label::Label,
    menu::{DropdownMenu as _, PopupMenuItem},
    resizable::{resizable_panel, v_resizable},
    scroll::ScrollableElement as _,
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
    store::mailbox::{FolderRole, Summary},
};
use mailstronaut_mail::imap::FlagChange;

use super::{Panes, ReaderMode, View, WebImages, Workspace};
use crate::{conversation::Line, mailbox::Row};

impl Workspace {
    pub(super) fn reader(&self, panes: Panes, cx: &Context<Self>) -> AnyElement {
        let chosen = self.chosen(cx).len();
        if chosen > 1 {
            return Empty::new()
                .size_full()
                .header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(format!("{chosen} conversations selected")))
                        .description(
                            EmptyDescription::new()
                                .child("Archive, move or mark them together below the list."),
                        ),
                )
                .into_any_element();
        }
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
        let page = self.conversation_page(row, cx);
        div()
            .id("reader-pane")
            .size_full()
            .flex()
            .flex_col()
            .child(self.reader_toolbar(row, panes, cx))
            .when(self.unformatted == Some(self.reading_generation), |view| {
                view.child(
                    Label::new("This message could not be formatted, so this is its plain text.")
                        .flex_none()
                        .px_6()
                        .py_2()
                        .text_sm()
                        .text_color(muted),
                )
            })
            .child(div().flex_1().min_h_0().map(|view| {
                if self.answering(cx) {
                    view.child(
                        v_resizable("reader-reply")
                            .child(resizable_panel().child(page))
                            .child(
                                resizable_panel()
                                    .size(px(340.))
                                    .size_range(px(200.)..px(900.))
                                    .child(
                                        div()
                                            .size_full()
                                            .border_t_1()
                                            .border_color(cx.theme().border)
                                            .child(self.composer.clone()),
                                    ),
                            ),
                    )
                } else {
                    view.child(page)
                }
            }))
            .into_any_element()
    }

    /// The whole conversation as one page: its subject, earlier messages as lines, the open
    /// message, later ones as lines, and ways to answer.
    fn conversation_page(&self, row: &Row, cx: &Context<Self>) -> impl IntoElement {
        let (earlier, later) = self.conversation.read(cx).around(row.id);
        let border = cx.theme().border;
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("conversation-page")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.page)
                    .child(
                        Label::new(match self.reading.subject() {
                            Some(subject) => subject.to_owned(),
                            None if row.subject.trim().is_empty() => "(no subject)".to_owned(),
                            None => row.subject.clone(),
                        })
                        .px_6()
                        .pt_4()
                        .pb_3()
                        .text_xl()
                        .font_semibold(),
                    )
                    .children(earlier.into_iter().map(|line| match line {
                        Line::Message(member) => self.member_line(member, cx).into_any_element(),
                        Line::Folded(count) => Self::folded_line(count, cx).into_any_element(),
                    }))
                    .child(self.open_message(row, cx))
                    .children(
                        later
                            .into_iter()
                            .map(|member| self.member_line(member, cx).into_any_element()),
                    )
                    .when(!self.answering(cx) && !self.demo, |view| {
                        view.child(
                            div()
                                .border_t_1()
                                .border_color(border)
                                .px_6()
                                .py_4()
                                .child(self.answers(cx)),
                        )
                    }),
            )
            .vertical_scrollbar(&self.page)
    }

    /// Where the open message is among the page's children, below the subject.
    pub(super) fn open_place(&self, open: i64, cx: &gpui::App) -> usize {
        1 + self.conversation.read(cx).around(open).0.len()
    }

    /// Another message of the conversation. Choosing it opens it in place of this one.
    fn member_line(&self, member: &Summary, cx: &Context<Self>) -> impl IntoElement + use<> {
        let target = self.conversation.read(cx).row(member);
        let zone = &self.list.read(cx).delegate().time_zone;
        let today = crate::mailbox::mailbox_today(zone);
        let muted = cx.theme().muted_foreground;
        Button::new(("conversation-message", member.id.cast_unsigned()))
            .ghost()
            .w_full()
            .h(px(44.))
            .px_6()
            .rounded(px(0.))
            .border_t_1()
            .border_color(cx.theme().border)
            .accessibility_label(format!(
                "{} · {} · {}",
                member.sender,
                member.preview,
                if member.seen { "Read" } else { "Unread" }
            ))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_sm()
                    .child(
                        crate::faces::avatar(
                            Some(&self.faces),
                            &member.sender,
                            member.address.as_deref(),
                        )
                        .small(),
                    )
                    .child(
                        Label::new(member.sender.clone())
                            .w(px(130.))
                            .flex_none()
                            .truncate()
                            .when(!member.seen, gpui::base::StyledExt::font_semibold),
                    )
                    .child(
                        Label::new(member.preview.clone())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(muted),
                    )
                    .child(
                        Label::new(crate::mailbox::short_date(member.received_at, zone, today))
                            .flex_none()
                            .text_xs()
                            .text_color(muted),
                    ),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open(target.clone(), window, cx);
            }))
    }

    fn folded_line(count: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        Button::new("unfold-conversation")
            .ghost()
            .w_full()
            .h(px(32.))
            .rounded(px(0.))
            .border_t_1()
            .border_color(cx.theme().border)
            .label(match count {
                1 => "1 more message".to_owned(),
                count => format!("{count} more messages"),
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.conversation
                    .update(cx, crate::conversation::Conversation::unfold);
            }))
    }

    fn open_message(&self, row: &Row, cx: &Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let quote = (self.reader_mode == ReaderMode::Html)
            .then(|| self.html_reader.read(cx).quote())
            .flatten();
        div()
            .w_full()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(self.reader_header(row, cx))
            .when_some(self.opened_message.as_ref(), |view, message| {
                view.children(self.attention(cx))
                    .children(self.translate_line(cx))
                    .children(self.invitation(cx))
                    .child(self.received_attachments(message, cx))
                    .child(self.remote_attachments(cx))
            })
            .map(|view| {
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

    /// Ways to answer at the end of the conversation, or to go on with an answer begun before.
    fn answers(&self, cx: &Context<Self>) -> impl IntoElement {
        let headers = self.opened_message.as_ref().map(|message| &message.headers);
        let several = headers.is_some_and(|headers| headers.to.len() + headers.cc.len() > 1);
        let unfinished = self
            .selected
            .as_ref()
            .zip(headers.and_then(|headers| headers.message_id.as_deref()))
            .and_then(|(row, id)| self.composer.read(cx).unfinished_reply(&row.account, id));
        let unavailable = self.opened_message.is_none();
        let answer = |id: &'static str, icon: AssetIcon, label: &'static str, kind: Kind| {
            Button::new(id)
                .outline()
                .icon(icon)
                .label(label)
                .disabled(unavailable)
                .on_click(cx.listener(move |this, _, window, cx| this.respond(kind, window, cx)))
        };
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .when_some(unfinished, |view, draft| {
                view.child(
                    Button::new("continue-reply")
                        .primary()
                        .icon(AssetIcon::FilePen)
                        .label("Continue your reply")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.continue_reply(draft.clone(), window, cx);
                        })),
                )
            })
            .child(answer(
                "answer-reply",
                AssetIcon::Reply,
                "Reply",
                Kind::Reply,
            ))
            .when(several, |view| {
                view.child(answer(
                    "answer-all",
                    AssetIcon::ReplyAll,
                    "Reply all",
                    Kind::ReplyAll,
                ))
            })
            .child(answer(
                "answer-forward",
                AssetIcon::Forward,
                "Forward",
                Kind::Forward,
            ))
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
            .px_6()
            .py_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        crate::faces::avatar(
                            Some(&self.faces),
                            &row.sender,
                            row.address.as_deref(),
                        )
                        .small(),
                    )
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
        // The data of a meeting shown above is no file to anybody, unless the sender named it.
        let shown = self.meeting.as_ref().map(|meeting| meeting.attachment);
        let mut listed = message.listed_attachments();
        listed.retain(|(index, part)| Some(*index) != shown || part.name.is_some());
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

    fn reader_toolbar(&self, row: &Row, panes: Panes, cx: &Context<Self>) -> impl IntoElement {
        let unavailable = self.opened_message.is_none() || self.demo;
        let respond = |kind: Kind| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                this.respond(kind, window, cx);
            }
        };
        let relocate = |role: FolderRole| {
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                let rows = this.selected.clone().into_iter().collect();
                this.move_to_role(rows, role, window, cx);
            }
        };
        Toolbar::new("message-actions")
            .flex_none()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .when(panes == Panes::One, |bar| {
                bar.content(Self::back_button(cx))
            })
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
                    .content(div().children(self.link_menu(cx)))
                    .content(self.more_menu(cx)),
            )
    }

    fn remind_control(&self, row: &Row, cx: &Context<Self>) -> impl IntoElement + use<> {
        let scheduled = self.reminders.read(cx).is_scheduled(&row.account, row.id);
        let name = if scheduled {
            "Reminder set"
        } else {
            "Remind me"
        };
        let button = Button::new("remind-me")
            .ghost()
            .icon(if scheduled {
                AssetIcon::AlarmClockCheck
            } else {
                AssetIcon::AlarmClock
            })
            .selected(scheduled)
            .accessibility_label(name)
            .tooltip(name);
        self.remind_menu(button, cx)
    }

    /// When to be reminded of the open message, under any button.
    pub(super) fn remind_menu(
        &self,
        button: Button,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let workspace = cx.entity().downgrade();
        button.disabled(self.demo).dropdown_menu(move |menu, _, _| {
            let preset =
                |menu: gpui::component::menu::PopupMenu, label: &'static str, when: When| {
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
        // Mail in the reader's own language has no line that offers this.
        let languages = if self.offers_translation() {
            Vec::new()
        } else {
            self.readable_in().map_or_else(Vec::new, |(_, to)| to)
        };
        Button::new("message-more-menu")
            .ghost()
            .icon(AssetIcon::Ellipsis)
            .accessibility_label("More")
            .tooltip("More")
            .disabled(!formatted)
            .dropdown_menu(move |menu, _, _| {
                let menu = languages.iter().fold(menu, |menu, to| {
                    let (workspace, to) = (workspace.clone(), to.clone());
                    let label = format!("Translate to {}", crate::languages::name(&to));
                    menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        _ = workspace.update(cx, |this, cx| this.translate_to(&to, window, cx));
                    }))
                });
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

    fn link_menu(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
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
                                && this.view == View::Inbox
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
