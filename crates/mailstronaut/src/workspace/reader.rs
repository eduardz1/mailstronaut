//! The open message: its commands, sender, conversation, attachments and body.

mod about;
mod files;
mod message;
mod toolbar;

use gpui::assets::IconName as AssetIcon;
use gpui::base::StyledExt as _;
use gpui::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    empty::{
        Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant,
        EmptyTitle,
    },
    group_box::{GroupBox, GroupBoxVariants as _},
    label::Label,
    resizable::{h_resizable, resizable_panel, v_resizable},
    scroll::ScrollableElement as _,
};
use gpui::{
    AnyElement, App, Context, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, StyleRefinement, Styled, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_core::reply::Kind;

use super::{Panes, Workspace, panes::WIDEST_LETTER};
use crate::{conversation::Line, mailbox::Row};

/// A message is no wider than this and stays in the middle, so that on a large screen the eye
/// does not have to travel from the sender to the date. In a small one mail needs the width more
/// than the space around it: much of it is made 600 px wide.
fn column<E: Styled>(part: E, panes: Panes) -> E {
    let beside = if panes.folders { px(20.) } else { px(0.) };
    part.w_full()
        .max_w(WIDEST_LETTER)
        .mx_auto()
        .px(beside)
        .py_1p5()
}

/// What one message lies on. Where it reaches from edge to edge it has no corners.
fn sheet(panes: Panes, cx: &App) -> GroupBox {
    let style = StyleRefinement::default()
        .p_0()
        .gap_0()
        .overflow_hidden()
        .bg(cx.theme().background);
    GroupBox::new().outline().content_style(if panes.folders {
        style.rounded(cx.theme().radius_lg)
    } else {
        style.rounded_none().border_x_0()
    })
}

/// The picture of a page with nothing on it.
fn picture(icon: AssetIcon) -> EmptyMedia {
    EmptyMedia::new()
        .with_variant(EmptyMediaVariant::Icon)
        .child(Icon::new(icon))
}

/// What a notice says needs this much, or what can be done about it goes on the next line.
pub(super) const NOTICE: gpui::Pixels = px(200.);

/// One line about the open message, with what can be done about it at its end.
pub(super) fn notice(icon: AssetIcon, colour: Hsla, behind: Hsla) -> Div {
    div()
        .flex_none()
        .pl_3()
        .pr_1()
        .py_1()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_x_2()
        .rounded_md()
        .bg(behind)
        .child(Icon::new(icon).small().flex_none().text_color(colour))
}

impl Workspace {
    pub(super) fn reader(&self, panes: Panes, cx: &Context<Self>) -> AnyElement {
        let empty = |head: EmptyHeader, commands: Option<AnyElement>| {
            div()
                .size_full()
                .flex()
                .flex_col()
                .bg(cx.theme().sidebar)
                .child(Self::head(panes, true))
                .child(
                    Empty::new()
                        .flex_1()
                        .header(head)
                        .children(commands.map(|commands| EmptyContent::new().child(commands))),
                )
                .into_any_element()
        };
        let chosen = self.chosen(cx).len();
        if chosen > 1 {
            return empty(
                EmptyHeader::new()
                    .media(picture(AssetIcon::ListChecks))
                    .title(
                        EmptyTitle::new()
                            .child(Label::new(format!("{chosen} conversations selected"))),
                    ),
                Some(self.choice_commands(cx)),
            );
        }
        let Some(row) = &self.selected else {
            return empty(
                EmptyHeader::new()
                    .media(picture(AssetIcon::Mail))
                    .title(EmptyTitle::new().child("No message selected"))
                    .description(
                        EmptyDescription::new().child("Choose a message to read it here."),
                    ),
                None,
            );
        };
        let muted = cx.theme().muted_foreground;
        div()
            .id("reader-pane")
            .size_full()
            .flex()
            .flex_col()
            // Around the messages, which lie on it like sheets of paper.
            .bg(cx.theme().sidebar)
            .child(Self::head(panes, true).child(self.reader_toolbar(row, panes, cx)))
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
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.page_and_answer(row, panes, cx)),
            )
            .into_any_element()
    }

    /// The message, and the answer that is being written to it: below it, or beside it where
    /// the window is short.
    fn page_and_answer(&self, row: &Row, panes: Panes, cx: &Context<Self>) -> AnyElement {
        let page = if panes.about.is_some() {
            self.letter(cx).into_any_element()
        } else {
            self.conversation_page(row, panes, cx).into_any_element()
        };
        if !self.answering(cx) {
            let Some(width) = panes.about else {
                return page;
            };
            return div()
                .size_full()
                .flex()
                .child(self.about(row, width, cx))
                .child(div().flex_1().min_w_0().h_full().child(page))
                .into_any_element();
        }
        let answer = div()
            .size_full()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(self.composer.clone());
        if panes.about.is_some() {
            return h_resizable("reader-reply-beside")
                .child(resizable_panel().child(page))
                .child(resizable_panel().child(answer))
                .into_any_element();
        }
        v_resizable("reader-reply")
            .child(resizable_panel().child(page))
            .child(
                resizable_panel()
                    .size(px(340.))
                    .size_range(px(200.)..px(900.))
                    .child(answer.border_t_1()),
            )
            .into_any_element()
    }

    /// Only the text, from the top of the window to its bottom.
    fn letter(&self, cx: &Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .bg(cx.theme().background)
            .child(
                div()
                    .id("conversation-page")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.page)
                    .child(
                        div()
                            .max_w(WIDEST_LETTER)
                            .child(self.message_body(cx))
                            .when(!self.answering(cx) && !self.demo, |view| {
                                view.child(div().px_6().pb_4().child(self.answers(cx)))
                            }),
                    ),
            )
            .vertical_scrollbar(&self.page)
    }

    fn subject(&self, row: &Row) -> String {
        match self.reading.subject() {
            Some(subject) => subject.to_owned(),
            None if row.subject.trim().is_empty() => "(no subject)".to_owned(),
            None => row.subject.clone(),
        }
    }

    /// The whole conversation as one page: its subject, earlier messages as lines, the open
    /// message, later ones as lines, and ways to answer.
    fn conversation_page(&self, row: &Row, panes: Panes, cx: &Context<Self>) -> impl IntoElement {
        let (earlier, later) = self.conversation.read(cx).around(row.id);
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
                        column(Label::new(self.subject(row)), panes)
                            .map(|subject| {
                                if panes.folders {
                                    subject.px_8()
                                } else {
                                    subject.px_6()
                                }
                            })
                            .pt_5()
                            .pb_3()
                            .text_size(px(22.))
                            .line_height(px(28.))
                            .font_semibold(),
                    )
                    .children(earlier.into_iter().map(|line| {
                        match line {
                            Line::Message(member) => column(div(), panes)
                                .child(sheet(panes, cx).child(self.member_line(member, cx)))
                                .into_any_element(),
                            Line::Folded(count) => {
                                column(Self::folded_line(count, cx), panes).into_any_element()
                            }
                        }
                    }))
                    .child(
                        column(div(), panes)
                            .child(sheet(panes, cx).child(self.open_message(row, cx))),
                    )
                    .children(later.into_iter().map(|member| {
                        column(div(), panes)
                            .child(sheet(panes, cx).child(self.member_line(member, cx)))
                            .into_any_element()
                    }))
                    .when(!self.answering(cx) && !self.demo, |view| {
                        view.child(
                            column(div(), panes)
                                .when(!panes.folders, Styled::px_6)
                                .pb_4()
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
}
