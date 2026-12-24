//! What the composer looks like.

use gpui::assets::IconName;
use gpui::base::StyledExt as _;
use gpui::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle},
    input::Input,
    label::Label,
    resizable::{h_resizable, resizable_panel},
    select::Select,
    separator::Separator,
    toolbar::Toolbar,
};
use gpui::{
    AnyElement, Context, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_core::store::drafts::Draft;

use super::{Activity, Composer, Event, recipients};
use crate::{
    scene::Scene,
    workspace::{FIELDS, Layout, Opened},
};

impl Composer {
    pub(super) fn toggle_copies(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.is_none() || self.busy() {
            return;
        }
        self.copies_open = !self.copies_open;
        if self.copies_open {
            self.cc.update(cx, |cc, cx| cc.focus(window, cx));
        } else if self.cc.focus_handle(cx).is_focused(window)
            || self.bcc.focus_handle(cx).is_focused(window)
        {
            self.to.update(cx, |to, cx| to.focus(window, cx));
        }
        cx.notify();
    }

    /// Whether this page brings its own top. The list of drafts alone in a window has none.
    pub fn has_bars(&self, layout: Layout) -> bool {
        self.draft.is_some() || layout.opened == Opened::Beside
    }

    /// The drafts and the open one, or only one of them where both do not fit.
    pub(super) fn page(&self, layout: Layout, cx: &Context<Self>) -> AnyElement {
        let column = || div().size_full().flex().flex_col();
        let rest = |part: AnyElement| div().flex_1().min_h_0().child(part);
        if self.inline {
            return column()
                .child(
                    div()
                        .flex_none()
                        .h(px(44.))
                        .px_2()
                        .flex()
                        .items_center()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(self.actions(cx)),
                )
                .children(self.problem(cx))
                .child(rest(self.main(false, cx)))
                .into_any_element();
        }
        let beside = layout.opened == Opened::Beside;
        if !beside && self.draft.is_none() {
            return column()
                .children(self.problem(cx))
                .child(rest(self.lists(cx).into_any_element()))
                .into_any_element();
        }
        let main = column()
            .bg(crate::look::sky(cx))
            .child(layout.bar(true).when(self.draft.is_some(), |bar| {
                bar.child(self.actions_beside(!beside, cx))
            }))
            .children(self.problem(cx))
            .child(rest(self.main(layout.facts, cx)));
        if !beside {
            return main.into_any_element();
        }
        let title = Label::new("Drafts & outbox").px_2().font_semibold();
        h_resizable("composer-panes")
            .child(
                resizable_panel()
                    .size(px(300.))
                    .size_range(px(220.)..px(460.))
                    .fixed()
                    .child(
                        column()
                            .bg(crate::look::sky(cx))
                            .child(layout.bar(false).child(title))
                            .child(rest(self.lists(cx).into_any_element())),
                    ),
            )
            .child(resizable_panel().child(main))
            .into_any_element()
    }

    /// The commands of the draft, after the way back to the others if those are out of sight.
    fn actions_beside(&self, back: bool, cx: &Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .when(back, |row| row.child(self.lists_button(cx)))
            .child(div().flex_1().min_w_0().child(self.actions(cx)))
    }

    fn main(&self, beside: bool, cx: &Context<Self>) -> AnyElement {
        self.draft.as_ref().map_or_else(
            || self.placeholder(cx).into_any_element(),
            |draft| self.editor(draft, beside, cx).into_any_element(),
        )
    }

    fn problem(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let error = self.error.clone()?;
        Some(
            div()
                .flex_none()
                .p_3()
                .child(Alert::error("composer-error", error).on_close(cx.listener(
                    |this, _, _, cx| {
                        this.error = None;
                        cx.notify();
                    },
                ))),
        )
    }

    /// Send first, then what can be added, then what happens to the draft.
    pub(super) fn actions(&self, cx: &Context<Self>) -> impl IntoElement {
        let busy = self.busy();
        let sending = matches!(
            self.activity,
            Activity::SendingDraft | Activity::SubmittingQueued
        );
        // Where it is narrow, the words about the draft give way and no button does.
        Toolbar::new("composer-actions")
            .w_full()
            .gap_1()
            // `content` keeps the primary style; a toolbar child is restyled as ghost.
            .content(
                Button::new("send-message")
                    .primary()
                    .icon(IconName::Send)
                    .label("Send")
                    .accessibility_label("Send message")
                    .tooltip("Send message · Ctrl+Enter")
                    .loading(self.activity == Activity::SendingDraft)
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.send(window, cx))),
            )
            .when(sending, |bar| {
                bar.child(
                    Button::new("cancel-send")
                        .ghost()
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.send_cancel.cancel();
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::new("attach-file")
                    .ghost()
                    .icon(IconName::Paperclip)
                    .accessibility_label("Attach files")
                    .tooltip("Attach files · up to 16 files, 20 MiB in total")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.attach(window, cx))),
            )
            .content(Separator::vertical().h_4().mx_1())
            .content(self.format_buttons(cx))
            .content(div().children(self.translate_button(cx)))
            .content(
                div().flex_1().min_w_0().px_2().child(
                    Label::new(self.status.clone())
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .truncate(),
                ),
            )
            .when(self.inline, |bar| {
                bar.child(
                    Button::new("expand-reply")
                        .ghost()
                        .icon(IconName::Maximize)
                        .accessibility_label("Write on a full page")
                        .tooltip("Write on a full page")
                        .disabled(busy)
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Expand))),
                )
            })
            .child(
                Button::new("discard-draft")
                    .ghost()
                    .icon(IconName::Trash)
                    .accessibility_label("Discard draft")
                    .tooltip("Discard draft")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.confirm_discard(window, cx);
                    })),
            )
    }

    /// One line of the header: a quiet name, and a field without a box of its own.
    pub(super) fn line(
        name: &'static str,
        field: impl IntoElement,
        end: Option<Button>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .px_6()
            .min_h_11()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Label::new(name)
                    .id(name)
                    .w(px(56.))
                    .flex_none()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
            )
            .child(div().flex_1().min_w_0().child(field))
            .children(end)
    }

    fn subject_line(&self, cx: &Context<Self>) -> impl IntoElement {
        Self::line(
            "Subject",
            Input::new(&self.subject)
                .appearance(false)
                .aria_label("Subject")
                .disabled(self.settled()),
            None,
            cx,
        )
    }

    /// Everybody in a field, below it where it is too narrow to show them all.
    fn people(&self, field: usize, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let text = [&self.to, &self.cc, &self.bcc][field].read(cx).value();
        let people = mailstronaut_core::people::listed(&text);
        (people.len() > 1).then(|| {
            div()
                .px_6()
                .py_2()
                .border_b_1()
                .border_color(cx.theme().border)
                .children(people.into_iter().enumerate().map(|(place, person)| {
                    Label::new(person.to_owned())
                        .id(("person", place + 100 * field))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .truncate()
                }))
        })
    }

    /// Whom it is from and goes to, and what it is about if that is not `beside`.
    fn fields(&self, beside: bool, cx: &Context<Self>) -> impl IntoElement {
        let busy = self.settled();
        let copies = (!self.copies_open).then(|| {
            Button::new("show-copies")
                .ghost()
                .small()
                .label("Cc Bcc")
                .accessibility_label("Show Cc and Bcc")
                .tooltip("Cc/Bcc · Ctrl+Shift+B")
                // Tab goes from one field to the next; here a space would press the button.
                .tab_stop(false)
                .disabled(busy)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_copies(window, cx)))
        });
        let people = |index: usize, name| {
            recipients::field(
                [&self.to, &self.cc, &self.bcc][index],
                &self.suggestions[index],
                name,
                busy,
            )
        };
        let listed = |field| beside.then(|| self.people(field, cx)).flatten();
        div()
            .flex_none()
            // An answer goes from the account that received the message.
            .when(!self.inline, |view| {
                view.child(Self::line(
                    "From",
                    Select::new(&self.identity)
                        .appearance(false)
                        .accessibility_label("Sending identity")
                        .disabled(busy),
                    None,
                    cx,
                ))
            })
            .child(Self::line("To", people(0, "To recipients"), copies, cx))
            .children(listed(0))
            .when(self.copies_open, |view| {
                view.child(Self::line("Cc", people(1, "Cc recipients"), None, cx))
                    .children(listed(1))
                    .child(Self::line("Bcc", people(2, "Bcc recipients"), None, cx))
                    .children(listed(2))
            })
            .when(!self.inline && !beside, |view| {
                view.child(self.subject_line(cx))
            })
    }

    /// Whom it goes to and what about, over the text or in a column beside it.
    fn editor(&self, draft: &Draft, beside: bool, cx: &Context<Self>) -> AnyElement {
        let sheet = self.sheet(draft, beside, cx);
        if !beside {
            return sheet;
        }
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .id("message-fields")
                    .flex_none()
                    .w(FIELDS)
                    .h_full()
                    .overflow_y_scroll()
                    .child(self.fields(true, cx))
                    .children(self.files(draft, cx).map(|files| div().p_4().child(files))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pl_1()
                    .pr_3()
                    .py_2()
                    .child(div().size_full().max_w(px(900.)).child(sheet)),
            )
            .into_any_element()
    }

    fn files(&self, draft: &Draft, cx: &Context<Self>) -> Option<AnyElement> {
        (!draft.attachments.is_empty()).then(|| self.attachments(draft, cx).into_any_element())
    }

    /// The text, on a sheet as a letter is read on, with what it is about. The other fields are
    /// on it too unless they are `beside`.
    pub(super) fn letter(
        &self,
        draft: &Draft,
        beside: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let quote = (!draft.content.quote.is_empty()).then(|| {
            let unfold = Button::new("unfold-quote")
                .outline()
                .xsmall()
                .icon(IconName::Ellipsis)
                .accessibility_label("Show the quoted message")
                .tooltip("The earlier message is sent below yours. Show and edit it")
                .disabled(self.settled())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.unfold_quote(window, cx);
                }));
            div().flex_none().px_6().py_1().child(unfold)
        });
        let text = div()
            .flex_1()
            .min_h_0()
            .max_w(px(860.))
            .w_full()
            .px_3()
            .pt_2()
            .child(self.text_area(cx));
        let sheet = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background);
        if beside {
            return sheet
                .rounded(cx.theme().radius_lg)
                .border_1()
                .border_color(cx.theme().border)
                .child(self.subject_line(cx))
                .child(text)
                .children(quote);
        }
        let files = self.files(draft, cx);
        sheet
            .child(self.fields(false, cx))
            .child(text)
            .children(quote)
            .children(files.map(|files| div().flex_none().px_6().py_2().child(files)))
    }

    /// Move the earlier message into the text, where it can be read and answered in pieces.
    fn unfold_quote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        let body = &mut draft.content.body;
        let cursor = self.body.read(cx).cursor();
        body.push_str("\n\n");
        body.push_str(&std::mem::take(&mut draft.content.quote));
        let text = body.clone();
        draft.revision = draft.revision.saturating_add(1);
        self.body.update(cx, |body, cx| {
            body.set_value(text, window, cx);
            body.set_selected_range(cursor..cursor, cx);
            body.focus(window, cx);
        });
        self.show_styles(cx);
        self.schedule_autosave(cx);
        cx.notify();
    }

    /// Leaves the editor for the drafts, where both do not fit. The draft is kept.
    fn lists_button(&self, cx: &Context<Self>) -> Button {
        Button::new("all-drafts")
            .ghost()
            .icon(IconName::ArrowLeft)
            .accessibility_label("All drafts")
            .tooltip("All drafts")
            .disabled(self.busy())
            .on_click(cx.listener(|this, _, window, cx| {
                this.flush(cx);
                this.close_editor(window, cx);
                this.status = "".into();
            }))
    }

    fn placeholder(&self, cx: &Context<Self>) -> impl IntoElement {
        let place = div().size_full().flex().items_center().justify_center();
        if self.activity == Activity::Loading {
            // Large files of a forwarded message take a moment to copy.
            return place.child(Empty::new().header(
                EmptyHeader::new().title(EmptyTitle::new().child("Preparing the message…")),
            ));
        }
        place.child(
            Empty::new()
                .header(
                    EmptyHeader::new()
                        .media(EmptyMedia::new().child(Scene::Drift))
                        .title(EmptyTitle::new().child("No draft open"))
                        .description(
                            EmptyDescription::new()
                                .child("Start a new message, or open a saved draft from the list."),
                        ),
                )
                .child(
                    Button::new("new-message-empty")
                        .primary()
                        .label("New message")
                        .disabled(self.store.is_none() || self.identities.is_empty())
                        .on_click(cx.listener(|this, _, window, cx| this.compose_new(window, cx))),
                ),
        )
    }
}
