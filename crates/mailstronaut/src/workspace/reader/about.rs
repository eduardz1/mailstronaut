//! What is said about a message, beside it: where the window is short, the text of the message
//! needs all of the height.

use crate::{conversation::Line, mailbox::Row};
use gpui::base::StyledExt as _;
use gpui::component::{ActiveTheme as _, Sizable as _, label::Label, separator::Separator};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};

use super::super::Workspace;

impl Workspace {
    /// Subject, sender, deadline and files, and the other messages of the conversation.
    pub(super) fn about(&self, row: &Row, width: Pixels, cx: &Context<Self>) -> impl IntoElement {
        div()
            .id("message-about")
            .flex_none()
            .w(width)
            .h_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(cx.theme().border)
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                Label::new(self.subject(row))
                    .flex_none()
                    .text_size(px(17.))
                    .line_height(px(22.))
                    .font_semibold(),
            )
            .child(self.sender_beside(row, cx))
            .when_some(self.opened_message.as_ref(), |view, message| {
                view.children(self.facts(message, true, cx))
            })
            .children(self.members(row, cx))
    }

    fn sender_beside(&self, row: &Row, cx: &Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let zone = &self.list.read(cx).delegate().time_zone;
        let received = crate::mailbox::dates::long_date(row.received_at, zone);
        div()
            .flex_none()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        crate::faces::avatar(
                            Some(&self.faces),
                            &row.sender,
                            row.address.as_deref(),
                        )
                        .with_size(px(34.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                Label::new(row.sender.clone())
                                    .id("sender")
                                    .text_sm()
                                    .font_semibold()
                                    .truncate(),
                            )
                            .child(
                                Label::new(received)
                                    .id("received")
                                    .text_xs()
                                    .text_color(muted)
                                    .truncate(),
                            ),
                    ),
            )
            .child(self.recipients_line(cx).mt_1())
            .children(self.shown_details(row, cx))
    }

    /// The whole conversation as a short list, with the open message marked in it.
    fn members(&self, row: &Row, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let conversation = self.conversation.read(cx);
        let (earlier, later) = conversation.around(row.id);
        if earlier.is_empty() && later.is_empty() {
            return None;
        }
        let open = conversation.member(row.id);
        Some(
            div()
                .flex_none()
                .child(Separator::horizontal())
                .child(
                    Label::new("Conversation")
                        .pt_2()
                        .pb_1()
                        .text_xs()
                        .font_semibold()
                        .text_color(cx.theme().muted_foreground),
                )
                .children(earlier.into_iter().map(|line| match line {
                    Line::Message(member) => {
                        self.member_beside(member, false, cx).into_any_element()
                    }
                    Line::Folded(count) => Self::folded_line(count, cx).py_1().into_any_element(),
                }))
                .children(open.map(|member| self.member_beside(member, true, cx)))
                .children(
                    later
                        .into_iter()
                        .map(|member| self.member_beside(member, false, cx)),
                ),
        )
    }
}
