//! One message of a conversation: its header and its body.

use crate::mailbox::Row;
use gpui::assets::IconName as AssetIcon;
use gpui::base::StyledExt as _;
use gpui::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    description_list::DescriptionList,
    input::Textarea,
    label::Label,
    menu::{DropdownMenu as _, PopupMenuItem},
    separator::Separator,
};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_core::{
    mime::{Mailbox, Projection},
    store::mailbox::Summary,
};

use super::{
    super::{ReaderMode, View, WebImages, Workspace},
    NOTICE, notice,
};

/// Who a message went to, in the few words that fit beside its sender.
pub(super) fn recipients(to: &[Mailbox], cc: &[Mailbox]) -> String {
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

impl Workspace {
    /// Another message of the conversation. Choosing it opens it in place of this one.
    pub(super) fn member_line(&self, member: &Summary, cx: &Context<Self>) -> Button {
        let muted = cx.theme().muted_foreground;
        self.member_button(member, cx).h(px(48.)).px_6().child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap_3()
                .text_sm()
                .child(
                    // In a line with the larger picture of the open message.
                    div().w(px(38.)).flex().justify_center().child(
                        crate::faces::avatar(
                            Some(&self.faces),
                            &member.sender,
                            member.address.as_deref(),
                        )
                        .small(),
                    ),
                )
                .child(
                    Label::new(member.sender.clone())
                        .w(px(150.))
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
                    Label::new(self.member_date(member, cx))
                        .flex_none()
                        .text_xs()
                        .text_color(muted),
                ),
        )
    }

    /// The same where there is no width for its first words.
    pub(super) fn member_beside(&self, member: &Summary, open: bool, cx: &Context<Self>) -> Button {
        self.member_button(member, cx)
            .h(px(32.))
            .px_2()
            .when(open, |line| line.bg(cx.theme().list_active))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .child(
                        crate::faces::avatar(
                            Some(&self.faces),
                            &member.sender,
                            member.address.as_deref(),
                        )
                        .with_size(px(20.)),
                    )
                    .child(
                        Label::new(member.sender.clone())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(!member.seen, gpui::base::StyledExt::font_semibold),
                    )
                    .child(
                        Label::new(self.member_date(member, cx))
                            .flex_none()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    ),
            )
    }

    fn member_date(&self, member: &Summary, cx: &Context<Self>) -> String {
        let zone = &self.list.read(cx).delegate().time_zone;
        let today = crate::mailbox::dates::mailbox_today(zone);
        crate::mailbox::dates::short_date(member.received_at, zone, today)
    }

    fn member_button(&self, member: &Summary, cx: &Context<Self>) -> Button {
        let target = self.conversation.read(cx).row(member);
        Button::new(("conversation-message", member.id.cast_unsigned()))
            .ghost()
            .w_full()
            .accessibility_label(format!(
                "{} · {} · {}",
                member.sender,
                member.preview,
                if member.seen { "Read" } else { "Unread" }
            ))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open(target.clone(), window, cx);
            }))
    }

    pub(super) fn folded_line(count: usize, cx: &Context<Self>) -> gpui::Div {
        let line = || Separator::horizontal().flex_1();
        div()
            .flex()
            .items_center()
            .child(line())
            .child(
                Button::new("unfold-conversation")
                    .outline()
                    .small()
                    .rounded_full()
                    .label(match count {
                        1 => "1 more message".to_owned(),
                        count => format!("{count} more messages"),
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.conversation
                            .update(cx, crate::conversation::Conversation::unfold);
                    })),
            )
            .child(line())
    }

    pub(super) fn open_message(&self, row: &Row, cx: &Context<Self>) -> gpui::Div {
        div()
            .w_full()
            .pb_2()
            .child(self.reader_header(row, cx))
            .when_some(self.opened_message.as_ref(), |view, message| {
                let facts = self.facts(message, false, cx);
                view.when(!facts.is_empty(), |view| {
                    view.child(
                        div()
                            .px_6()
                            .pt_2()
                            .pb_3()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .children(facts),
                    )
                })
            })
            .child(self.message_body(cx))
    }

    /// What is known about a message besides its text.
    pub(super) fn facts(
        &self,
        message: &Projection,
        beside: bool,
        cx: &Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        [
            self.attention(cx).map(IntoElement::into_any_element),
            self.web_images_line(cx).map(IntoElement::into_any_element),
            self.translate_line(cx).map(IntoElement::into_any_element),
            self.invitation(cx).map(IntoElement::into_any_element),
            self.received_attachments(message, beside, cx),
            self.remote_attachments(beside, cx),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The text of the message.
    pub(super) fn message_body(&self, cx: &Context<Self>) -> gpui::Div {
        let muted = cx.theme().muted_foreground;
        let quote = (self.reader_mode == ReaderMode::Html)
            .then(|| self.html_reader.read(cx).quote())
            .flatten();
        div()
            .w_full()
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

    fn reader_header(&self, row: &Row, cx: &Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let zone = &self.list.read(cx).delegate().time_zone;
        let address = self
            .opened_message
            .as_ref()
            .and_then(|message| message.headers.from.first())
            .and_then(|from| from.address.clone())
            .filter(|address| *address != row.sender);
        div()
            .px_6()
            .pt_4()
            .pb_2()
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
                        .with_size(px(38.)),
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
                            .child(self.recipients_line(cx)),
                    )
                    .child(
                        Label::new(crate::mailbox::dates::long_date(row.received_at, zone))
                            .flex_none()
                            .text_sm()
                            .text_color(muted),
                    ),
            )
            .children(self.shown_details(row, cx))
    }

    /// Whom the message went to, and a button for the rest.
    pub(super) fn recipients_line(&self, cx: &Context<Self>) -> gpui::Div {
        let muted = cx.theme().muted_foreground;
        let headers = self.opened_message.as_ref().map(|message| &message.headers);
        let recipients = headers.map(|headers| recipients(&headers.to, &headers.cc));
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
            )
    }

    /// Everybody and every date, after a click.
    pub(super) fn shown_details(
        &self,
        row: &Row,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let message = self.opened_message.as_ref().filter(|_| self.headers_open)?;
        let zone = &self.list.read(cx).delegate().time_zone;
        Some(Self::message_details(message, row, zone))
    }

    fn message_details(message: &Projection, row: &Row, zone: &str) -> impl IntoElement + use<> {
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
            details = details.item("Sent", crate::mailbox::dates::date(date, zone), 1);
        }
        div()
            .id("message-details-scroll")
            .max_h(px(180.))
            .overflow_y_scroll()
            .mt_3()
            .child(
                details
                    .item(
                        "Received",
                        crate::mailbox::dates::date(row.received_at, zone),
                        1,
                    )
                    .item("Account", row.account.clone(), 1),
            )
    }

    /// Shown only for a message with images that were left out.
    fn web_images_line(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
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
            )
            .child(
                Label::new("Pictures from the web were left out.")
                    .id("web-images")
                    .flex_1()
                    .min_w(NOTICE)
                    .truncate()
                    .text_sm(),
            )
            .child(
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
                    .on_click(cx.listener(|this, _, window, cx| this.load_web_images(window, cx))),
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
