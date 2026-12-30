//! What is known of the open message beside its text: who wrote it and when, what it asks for, its
//! files, and the other messages of the conversation. It stands over the text or in a column
//! beside it, which `narrow` tells.

use gpui::base::StyledExt as _;
use gpui::component::{
    ActiveTheme as _, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    description_list::DescriptionList,
    label::Label,
    scroll::ScrollableElement as _,
    separator::Separator,
};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_core::{
    mime::{Headers, Mailbox, visible},
    store::mailbox::Summary,
};

use super::super::{Layout, Workspace, unfold::Piece};
use crate::{
    conversation::Line,
    faces,
    mailbox::{Row, dates},
};

/// So many recipients are named beside the sender.
const SHOWN: usize = 3;
/// Mail that took longer than this many seconds says when it was sent.
const LATE: u64 = 600;

/// Who a message went to, in the few words that fit beside its sender.
pub(super) fn recipients(to: &[Mailbox], cc: &[Mailbox]) -> String {
    let mut people = to.iter().chain(cc).filter_map(|mailbox| {
        mailbox
            .name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .or(mailbox.address.as_deref())
    });
    let shown: Vec<_> = people.by_ref().take(SHOWN).collect();
    let rest = people.count();
    match (shown.is_empty(), rest) {
        (true, _) => "to undisclosed recipients".into(),
        (false, 0) => format!("to {}", shown.join(", ")),
        (false, 1) => format!("to {} and 1 other", shown.join(", ")),
        (false, rest) => format!("to {} and {rest} others", shown.join(", ")),
    }
}

/// The name of somebody, unless a program wrote the address in its place.
fn name(person: &Mailbox) -> Option<&str> {
    let name = person.name.as_deref()?.trim();
    let address = person.address.as_deref().unwrap_or_default();
    (!name.is_empty() && !name.eq_ignore_ascii_case(address)).then_some(name)
}

/// Names with their addresses.
fn addresses(people: &[Mailbox]) -> Vec<String> {
    let people = people
        .iter()
        .map(|person| match (name(person), &person.address) {
            (Some(name), Some(address)) => visible(&format!("{name} <{address}>")),
            (Some(name), None) => visible(name),
            (None, Some(address)) => visible(address),
            (None, None) => "—".into(),
        });
    people.collect()
}

/// What the lines beside the sender leave out: addresses behind names, who got only a copy, and
/// anything out of the ordinary. Most letters have nothing of the kind.
fn details(headers: &Headers, received: i64, zone: &str) -> Vec<(&'static str, Vec<String>)> {
    let named = |mailbox: &Mailbox| mailbox.address.is_some() && name(mailbox).is_some();
    let place = |mailboxes: &[Mailbox]| -> Vec<_> {
        let addresses = mailboxes
            .iter()
            .filter_map(|mailbox| mailbox.address.as_deref());
        addresses.map(str::to_lowercase).collect()
    };
    let Headers { to, cc, .. } = headers;
    let mut details = Vec::new();
    if headers.from.len() > 1 {
        details.push(("From", addresses(&headers.from)));
    }
    if !to.is_empty() && (!cc.is_empty() || to.len() > SHOWN || to.iter().any(named)) {
        details.push(("To", addresses(to)));
    }
    if !cc.is_empty() {
        details.push(("Cc", addresses(cc)));
    }
    if !headers.reply_to.is_empty() && place(&headers.reply_to) != place(&headers.from) {
        details.push(("Reply to", addresses(&headers.reply_to)));
    }
    let late = |sent: &i64| received.abs_diff(*sent) > LATE;
    if let Some(sent) = headers.date.filter(late) {
        details.push(("Sent", vec![dates::long_date(sent, zone)]));
    }
    details
}

impl Workspace {
    /// The column beside a letter.
    pub(super) fn facts(&self, row: &Row, layout: Layout, cx: &Context<Self>) -> impl IntoElement {
        let facts = div()
            .px_4()
            .pt_2()
            .pb_4()
            .flex()
            .flex_col()
            .gap_3()
            // Where there is height enough it stands over both columns.
            .children(layout.short.then(|| {
                self.shown_subject(row)
                    .flex_none()
                    .text_size(px(18.))
                    .line_height(px(24.))
            }))
            .children(self.about(row, true, cx))
            .children(self.others(row, cx));
        div()
            .relative()
            .flex_none()
            .w(layout.beside())
            .h_full()
            .child(
                div()
                    .id("message-facts")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.facts)
                    .child(self.coming("opened-facts", facts)),
            )
            .vertical_scrollbar(&self.facts)
    }

    /// What one wants to know of a letter while answering it, where its facts have made way. What it asks for is over it.
    pub(super) fn in_brief(&self, row: &Row, cx: &Context<Self>) -> impl IntoElement {
        let zone = &self.list.read(cx).delegate().time_zone;
        let quiet = |text: String| {
            Label::new(text)
                .flex_none()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
        };
        let files = self
            .open
            .message
            .as_ref()
            .map_or(0, |message| message.listed_attachments().len());
        let files = match files {
            0 => None,
            1 => Some("1 file".to_owned()),
            files => Some(format!("{files} files")),
        };
        let line = div()
            .flex()
            .items_center()
            .gap_2()
            .child(faces::avatar(
                Some(&self.faces),
                &row.sender,
                row.address.as_deref(),
                px(24.),
                cx,
            ))
            .child(
                Label::new(row.sender.clone())
                    .flex_none()
                    .max_w(px(200.))
                    .truncate()
                    .font_semibold(),
            )
            .child(self.shown_subject(row).flex_1().min_w_0().truncate())
            .children(files.map(|files| quiet(files).id("brief-files")))
            .child(quiet(dates::long_date(row.received_at, zone)).id("brief-date"));
        div()
            .flex_none()
            .px_4()
            .py_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(line)
    }

    /// Everything about the open message, from the sender to the files.
    pub(super) fn about(&self, row: &Row, narrow: bool, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut parts = vec![self.reader_header(row, narrow, cx).into_any_element()];
        if let Some(message) = &self.open.message {
            parts.extend(self.attention(cx).map(IntoElement::into_any_element));
            parts.extend(self.web_images_line(cx).map(IntoElement::into_any_element));
            parts.extend(self.translate_line(cx).map(IntoElement::into_any_element));
            parts.extend(self.invitation(cx).map(IntoElement::into_any_element));
            parts.extend(self.received_attachments(message, narrow, cx));
            parts.extend(self.remote_attachments(narrow, cx));
        }
        parts
    }

    fn reader_header(&self, row: &Row, narrow: bool, cx: &Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let zone = &self.list.read(cx).delegate().time_zone;
        let headers = self.open.message.as_ref().map(|message| &message.headers);
        let from = headers.map_or(&[][..], |headers| headers.from.as_slice());
        let address = from.first().map_or_else(
            || headers.map(|_| "no address".to_owned()),
            |from| {
                let address = from.address.as_deref();
                Some(address.map_or_else(|| "no address".into(), visible))
            },
        );
        let address = address.filter(|address| *address != row.sender);
        let sender = match from.len() {
            0 | 1 => row.sender.clone(),
            2 => format!("{} and 1 other", row.sender),
            more => format!("{} and {} others", row.sender, more - 1),
        };
        let recipients = headers.map(|headers| recipients(&headers.to, &headers.cc));
        let details =
            headers.map_or_else(Vec::new, |headers| details(headers, row.received_at, zone));
        // Addresses are never cut off: the end of one can be what tells who wrote.
        let quiet = |text: String| Label::new(text).text_sm().text_color(muted);
        let date = quiet(dates::long_date(row.received_at, zone)).id("message-date");
        let (below, beside) = if narrow {
            (Some(date), None)
        } else {
            (None, Some(date.flex_none()))
        };
        let from = div()
            .when(!narrow, |from| from.flex().items_baseline().gap_2())
            // The name is whatever the sender likes, so that is what gives way to the address.
            .child(
                Label::new(sender)
                    .font_semibold()
                    .min_w_0()
                    .flex_shrink(10_000.)
                    .truncate(),
            )
            .children(address.map(|address| quiet(address).id("address").min_w_0()));
        let to = div()
            .flex()
            .items_end()
            .gap_1()
            .child(
                quiet(recipients.unwrap_or_default())
                    .id("recipients")
                    .min_w_0(),
            )
            .children((!details.is_empty()).then(|| self.details_button(cx)))
            .children(self.unsubscribe_button(cx))
            .when(narrow, gpui::Styled::flex_wrap);
        div()
            .flex_none()
            .child(
                div()
                    .flex()
                    .when(!narrow, gpui::Styled::items_center)
                    .gap_3()
                    .child(faces::avatar(
                        Some(&self.faces),
                        &row.sender,
                        row.address.as_deref(),
                        px(38.),
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(from)
                            .child(to)
                            .children(below),
                    )
                    .children(beside),
            )
            .when(self.open.headers && !details.is_empty(), |view| {
                let list = DescriptionList::new()
                    .columns(1)
                    .bordered(false)
                    .small()
                    .label_width(px(76.));
                let list = details.into_iter().fold(list, |list, (name, values)| {
                    let values = values.into_iter().enumerate();
                    let values = values.map(|(line, value)| Label::new(value).id((name, line)));
                    let values = div().pt(px(2.)).pb_1p5().flex().flex_col().children(values);
                    list.item(name, values.into_any_element(), 1)
                });
                view.child(
                    div()
                        .id("message-details-list")
                        .mt_3()
                        .text_sm()
                        .child(list),
                )
            })
    }

    fn details_button(&self, cx: &Context<Self>) -> Button {
        let (icon, words) = if self.open.headers {
            (IconName::ChevronUp, "Hide details")
        } else {
            (IconName::ChevronDown, "Show details")
        };
        Button::new("message-details")
            .ghost()
            .xsmall()
            .icon(icon)
            .accessibility_label(words)
            .tooltip(words)
            .on_click(cx.listener(|this, _, _, cx| {
                this.open.headers = !this.open.headers;
                cx.notify();
            }))
    }

    /// Another message of the conversation. Choosing it opens it in place of this one.
    pub(super) fn member_line(&self, member: &Summary, cx: &Context<Self>) -> Button {
        let target = self.open.conversation.read(cx).row(member);
        let zone = &self.list.read(cx).delegate().time_zone;
        let today = dates::mailbox_today(zone);
        let muted = cx.theme().muted_foreground;
        Button::new(("conversation-message", member.id.cast_unsigned()))
            .ghost()
            .w_full()
            .h(px(48.))
            .px_6()
            .accessibility_label(member_name(member))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_sm()
                    .child(
                        // In a line with the larger picture of the open message.
                        div()
                            .w(px(38.))
                            .flex()
                            .justify_center()
                            .child(faces::avatar(
                                Some(&self.faces),
                                &member.sender,
                                member.address.as_deref(),
                                px(24.),
                                cx,
                            )),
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
                        Label::new(dates::short_date(member.received_at, zone, today))
                            .flex_none()
                            .text_xs()
                            .text_color(muted),
                    ),
            )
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
                        if !cx.reduce_motion() {
                            this.unfold.set_out();
                        }
                        this.open
                            .conversation
                            .update(cx, crate::conversation::Conversation::unfold);
                    })),
            )
            .child(line())
    }

    /// The whole conversation as a list beside the letter, with the open message in its place.
    pub(super) fn others(&self, row: &Row, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let (earlier, later) = self.open.conversation.read(cx).around(row.id);
        if earlier.is_empty() && later.is_empty() {
            return None;
        }
        // It goes from the one that was open before to this one, below what they say.
        let mark = div()
            .w_full()
            .h_full()
            .rounded(cx.theme().radius)
            .bg(cx.theme().list_active);
        let mark = self.unfold.draw(Piece::Mark, false, mark);
        let here = div()
            .relative()
            .child(div().absolute().inset_0().child(mark))
            .px_2()
            .py_1()
            .child(self.member(
                "open-member",
                (&row.sender, row.address.as_deref()),
                &row.preview,
                row.received_at,
                cx,
            ));
        let member = |other: &Summary| self.member_entry(other, cx).into_any_element();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    Label::new("Conversation")
                        .text_xs()
                        .font_semibold()
                        .text_color(cx.theme().muted_foreground),
                )
                .children(earlier.into_iter().map(|line| match line {
                    Line::Message(other) => member(other),
                    Line::Folded(count) => Self::folded_line(count, cx).into_any_element(),
                }))
                .child(here)
                .children(later.into_iter().map(member)),
        )
    }

    /// Another message of the conversation, in two lines. Choosing it opens it.
    fn member_entry(&self, member: &Summary, cx: &Context<Self>) -> Button {
        let target = self.open.conversation.read(cx).row(member);
        Button::new(("conversation-message", member.id.cast_unsigned()))
            .ghost()
            .w_full()
            .h_auto()
            .px_2()
            .py_1()
            .accessibility_label(member_name(member))
            .child(self.member(
                "member",
                (&member.sender, member.address.as_deref()),
                &member.preview,
                member.received_at,
                cx,
            ))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open(target.clone(), window, cx);
            }))
    }

    fn member(
        &self,
        id: &'static str,
        (sender, address): (&str, Option<&str>),
        preview: &str,
        received: i64,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let zone = &self.list.read(cx).delegate().time_zone;
        let date = dates::short_date(received, zone, dates::mailbox_today(zone));
        let quiet = |name, text: String| {
            Label::new(text)
                .id(name)
                .text_xs()
                .text_color(cx.theme().muted_foreground)
        };
        div()
            .id(id)
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .child(faces::avatar(
                Some(&self.faces),
                sender,
                address,
                px(24.),
                cx,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Label::new(sender.to_owned())
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm(),
                            )
                            .child(quiet("member-date", date).flex_none()),
                    )
                    .child(quiet("member-preview", preview.to_owned()).truncate()),
            )
    }
}

fn member_name(member: &Summary) -> String {
    format!(
        "{} · {} · {}",
        member.sender,
        member.preview,
        if member.seen { "Read" } else { "Unread" }
    )
}

#[cfg(test)]
mod tests {
    use super::{details, recipients};

    #[test]
    fn a_long_recipient_list_becomes_a_few_names_and_a_count() {
        let raw = b"To: Ada <ada@example.test>, bob@example.test, Cy <cy@example.test>\r\nCc: Di <di@example.test>, Ed <ed@example.test>\r\n\r\nHi";
        let headers = mailstronaut_core::mime::project(raw).expect("mail").headers;
        assert_eq!(
            recipients(&headers.to, &headers.cc),
            "to Ada, bob@example.test, Cy and 2 others"
        );
        assert_eq!(recipients(&headers.to[..1], &[]), "to Ada");
        assert_eq!(recipients(&[], &[]), "to undisclosed recipients");
    }

    #[test]
    fn details_only_say_what_is_not_there_already() {
        let of = |lines: &str, received: i64| {
            let raw = format!("From: Ada <ada@example.test>\r\n{lines}\r\n\r\nHi");
            let message = mailstronaut_core::mime::project(raw.as_bytes()).expect("mail");
            details(&message.headers, received, "UTC")
        };
        let date = "Date: Thu, 1 Jan 1970 01:00:00 +0000";
        let plain = "To: \"Me@example.test\" <me@example.test>\r\nReply-To: ADA@example.test";
        assert_eq!(of(&format!("{date}\r\n{plain}"), 3630), []);
        let late = of(&format!("{date}\r\n{plain}"), 9000);
        assert_eq!(late, [("Sent", vec!["Thu 1 Jan 1970, 01:00".to_owned()])]);
        let names = |lines| of(lines, 0).into_iter().map(|(name, _)| name);
        assert!(names("To: Me <me@example.test>").eq(["To"]));
        assert!(names("To: a@b.test, c@b.test, d@b.test, e@b.test").eq(["To"]));
        assert!(
            names("To: a@b.test\r\nCc: c@b.test\r\nReply-To: list@b.test")
                .eq(["To", "Cc", "Reply to"])
        );
    }
}
