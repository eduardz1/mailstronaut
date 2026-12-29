//! The open message: its commands, sender, conversation, attachments and body.

mod facts;
mod message;
mod toolbar;

use gpui::assets::IconName as AssetIcon;
use gpui::base::StyledExt as _;
use gpui::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    group_box::{GroupBox, GroupBoxVariants as _},
    label::Label,
    resizable::{h_resizable, resizable_panel, v_resizable},
    scroll::ScrollableElement as _,
};
use gpui::{
    AnyElement, App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, StyleRefinement, Styled, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_core::{reply::Kind, store::mailbox::Summary};

use super::{ANSWER, Layout, Opened, Workspace, panes::WIDEST_LETTER, unfold::Piece};
use crate::{conversation::Line, mailbox::Row};

/// In the middle of a pane that is wider than a letter.
fn column<E: Styled>(part: E, layout: Layout) -> E {
    part.w_full()
        .max_w(WIDEST_LETTER)
        .mx_auto()
        .px(layout.margin())
        .py_1p5()
}

/// What one message lies on.
fn sheet(edge: bool, cx: &App) -> GroupBox {
    let style = StyleRefinement::default();
    let style = if edge {
        style
    } else {
        style.border_color(gpui::transparent_black())
    };
    GroupBox::new().outline().content_style(
        style
            .p_0()
            .gap_0()
            .overflow_hidden()
            .rounded(cx.theme().radius_lg)
            .bg(cx.theme().background),
    )
}

/// One line about the open message, with what can be done about it at its end, or below it in a
/// narrow column. It is as calm as what is around it, and only the mark before it has a colour.
pub(super) fn notice(
    mark: impl IntoElement,
    words: impl IntoElement,
    commands: Div,
    cx: &App,
) -> Div {
    div()
        .flex_none()
        .pl_3()
        .pr_1()
        .py_1()
        .flex()
        .gap_2()
        .rounded_md()
        .bg(cx.theme().foreground.opacity(0.045))
        .child(div().flex_none().h_6().flex().items_center().child(mark))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_6()
                .flex()
                .flex_wrap()
                .items_center()
                .child(div().flex_1().min_w(px(150.)).child(words))
                // The names of the commands begin where the words do.
                .child(commands.flex().flex_wrap().items_center().ml(px(-8.))),
        )
}

pub(super) fn subject(words: &str) -> Label {
    let words = if words.trim().is_empty() {
        "(no subject)"
    } else {
        words
    };
    Label::new(words.to_owned()).font_semibold()
}

/// The mark of a notice that asks for nothing.
pub(super) fn quiet(icon: AssetIcon, cx: &App) -> Icon {
    let colour = cx.theme().muted_foreground;
    Icon::new(icon).small().text_color(colour)
}

impl Workspace {
    pub(super) fn reader(&self, layout: Layout, covering: bool, cx: &Context<Self>) -> AnyElement {
        let Some(row) = &self.open.row else {
            return div().into_any_element();
        };
        let answering = self.answering(cx);
        let page = self.conversation_page(row, layout, cx);
        // At the end of the window, or below the list, which has the buttons of the window.
        let last = covering || layout.opened == Opened::Beside;
        div()
            .id("reader-pane")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            // Around the messages, which lie on it like sheets of paper.
            .bg(crate::look::sky(cx))
            .child(
                layout
                    .bar(last)
                    .child(self.reader_toolbar(row, layout, covering, cx)),
            )
            .when_some(self.remark(), |view, remark| {
                view.child(
                    Label::new(remark)
                        .id("message-remark")
                        .flex_none()
                        .px_6()
                        .py_2()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
            })
            .when(layout.facts && answering, |view| {
                view.child(self.in_brief(row, cx))
            })
            .when(layout.facts && !answering && !layout.short, |view| {
                let subject = self.large_subject(row).px_4().pt_3().pb_1();
                view.child(self.coming("opened-subject", subject))
            })
            .child(div().flex_1().min_h_0().map(|view| {
                if answering {
                    view.child(self.with_answer(layout, page, cx))
                } else if layout.facts {
                    view.flex()
                        .child(self.facts(row, layout, cx))
                        .child(div().flex_1().min_w_0().h_full().child(page))
                } else {
                    view.child(page)
                }
            }))
            .children(self.pointed(cx))
            .into_any_element()
    }

    /// What one has to know of the text before one trusts it to be all there is.
    fn remark(&self) -> Option<&'static str> {
        let status = &self.open.message.as_ref()?.status;
        if status.body_truncated || status.parts_truncated {
            Some("This message is very long. This is only its beginning.")
        } else if self.open.unformatted {
            Some("This message could not be formatted, so this is its plain text.")
        } else {
            None
        }
    }

    /// Where the link under the pointer leads, at the lower edge as in a browser. Its words can
    /// say anything.
    fn pointed(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let link = self.html_reader.read(cx).pointed()?;
        let address = link.as_str().to_owned();
        (self.open.mode == super::ReaderMode::Html).then(|| {
            div()
                .absolute()
                .left_0()
                .bottom_0()
                .max_w_full()
                .px_2()
                .py_1()
                .rounded_tr(cx.theme().radius)
                .bg(cx.theme().popover)
                .border_1()
                .border_color(cx.theme().border)
                .text_xs()
                .text_color(cx.theme().popover_foreground)
                .child(Label::new(address).id("link-address").truncate())
        })
    }

    /// An answer stands where the facts of the message were, or else below the message.
    fn with_answer(
        &self,
        layout: Layout,
        page: impl IntoElement,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let group = if layout.facts {
            let asked = self.attention(cx).map(|asked| div().px_2().child(asked));
            let page = div()
                .size_full()
                .flex()
                .flex_col()
                .children(asked)
                .child(div().flex_1().min_h_0().child(page));
            h_resizable("reader-answer").child(resizable_panel().child(page))
        } else {
            v_resizable("reader-reply").child(resizable_panel().child(page))
        };
        group.child(
            resizable_panel()
                .map(|panel| {
                    if layout.facts {
                        panel.size(layout.answer()).size_range(ANSWER)
                    } else {
                        panel.size(px(340.)).size_range(px(200.)..px(900.))
                    }
                })
                .child(div().size_full().child(self.composer.clone())),
        )
    }

    /// The sheet of the message stands elsewhere in its pane once its facts are beside it.
    fn moving(&self, sheet: GroupBox) -> Div {
        div().child(self.shift.draw(super::shift::Pane::Letter, None, sheet))
    }

    fn shown_subject(&self, row: &Row) -> Label {
        subject(self.open.reading.subject().unwrap_or(&row.subject))
    }

    fn large_subject(&self, row: &Row) -> Div {
        div()
            .flex_none()
            .text_size(px(22.))
            // The label has a line height of its own.
            .child(self.shown_subject(row).line_height(px(28.)))
    }

    /// The whole conversation as one page: its subject, earlier messages as lines, the open
    /// message, later ones as lines, and ways to answer. With a column beside it, it is only
    /// the letter and the ways to answer.
    fn conversation_page(&self, row: &Row, layout: Layout, cx: &Context<Self>) -> impl IntoElement {
        let page = div()
            .id("conversation-page")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.page);
        let answering = self.answering(cx);
        // Laid out, as the page is only made for a place in the window, but not seen.
        let unseen = |part: gpui::Div| part.when(self.before_page(cx), |part| part.opacity(0.));
        let answers = (!answering && !self.demo)
            .then(|| self.coming_page("opened-answers", layout.facts, unseen(self.answers(cx))));
        let page = if layout.facts {
            // The facts keep their distance from the sheet by themselves.
            let beside = |part: gpui::Div| {
                part.w_full()
                    .max_w(WIDEST_LETTER)
                    .when(answering, |part| part.pl(layout.margin()))
                    .pr(layout.margin())
            };
            page.child(unseen(beside(div())).py_2().child(self.coming_page(
                "opened-page",
                true,
                self.moving(sheet(true, cx).child(self.letter(cx))),
            )))
            .children(answers.map(|answers| beside(div()).pb_4().child(answers)))
            // An answer has the place where the conversation was listed.
            .children(
                answering
                    .then(|| self.others(row, cx))
                    .flatten()
                    .map(|others| beside(div()).pb_4().child(others)),
            )
        } else {
            let (earlier, later) = self.open.conversation.read(cx).around(row.id);
            let place = |piece, part: AnyElement| {
                let new = piece == Piece::Message(row.id);
                self.unfold.draw(piece, new, part)
            };
            let sheet = || sheet(!self.unfold.moves(), cx);
            let member = |member: &Summary| {
                let line = sheet().child(self.member_line(member, cx));
                let line = place(Piece::Message(member.id), line.into_any_element());
                column(div(), layout).child(line).into_any_element()
            };
            let about = div()
                .px_6()
                .pt_4()
                .pb_2()
                .flex()
                .flex_col()
                .gap_3()
                .children(self.about(row, false, cx));
            let about = self.coming("opened-about", about);
            let subject = column(self.large_subject(row), layout).px_8().pt_5().pb_3();
            page.child(place(
                Piece::Subject,
                self.coming("opened-subject", subject),
            ))
            .children(earlier.into_iter().map(|line| match line {
                Line::Message(message) => member(message),
                Line::Folded(count) => {
                    let line = Self::folded_line(count, cx).into_any_element();
                    let line = place(Piece::Folded, line);
                    column(div(), layout).child(line).into_any_element()
                }
            }))
            .child(column(div(), layout).child(place(
                Piece::Message(row.id),
                self.coming_page(
                    "opened-page",
                    false,
                    self.moving(sheet().child(div().w_full().child(about).child(self.letter(cx)))),
                ),
            )))
            .children(later.into_iter().map(member))
            .children(answers.map(|answers| {
                let answers = place(Piece::Answers, answers);
                column(div(), layout).pb_4().child(answers)
            }))
        };
        div()
            .relative()
            .size_full()
            .child(page)
            .vertical_scrollbar(&self.page)
    }

    /// Where the open message is among the page's children: below the subject and what came
    /// before it, unless those are beside it.
    pub(super) fn open_place(&self, open: i64, layout: Layout, cx: &App) -> usize {
        if layout.facts {
            0
        } else {
            1 + self.open.conversation.read(cx).around(open).0.len()
        }
    }

    /// Ways to answer at the end of the conversation, or to go on with an answer begun before.
    fn answers(&self, cx: &Context<Self>) -> gpui::Div {
        let headers = self.open.message.as_ref().map(|message| &message.headers);
        let several = headers.is_some_and(|headers| headers.to.len() + headers.cc.len() > 1);
        let unfinished = self
            .open
            .row
            .as_ref()
            .zip(headers.and_then(|headers| headers.message_id.as_deref()))
            .and_then(|(row, id)| self.composer.read(cx).unfinished_reply(&row.account, id));
        let unavailable = self.open.message.is_none();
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
            || self.open.message.as_ref().is_some_and(|message| {
                (message.html.is_some() || message.text.is_some())
                    && !message.status.encrypted_unsupported
            })
    }
}
