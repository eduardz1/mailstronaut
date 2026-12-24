//! What the composer looks like.

use gpui::assets::IconName;
use gpui::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
    input::Input,
    label::Label,
    select::Select,
    separator::Separator,
    toolbar::Toolbar,
};
use gpui::{
    Context, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_core::store::drafts::Draft;

use super::{Activity, Composer, Event, recipients};

/// Beside everything in a message.
const MARGIN: gpui::Pixels = px(24.);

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

    /// Send first, then what can be added, then what happens to the draft.
    pub(super) fn actions(&self, cx: &Context<Self>) -> impl IntoElement {
        let busy = self.busy();
        let sending = matches!(
            self.activity,
            Activity::SendingDraft | Activity::SubmittingQueued
        );
        Toolbar::new("composer-actions")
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
            .px(MARGIN)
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

    fn fields(&self, cx: &Context<Self>) -> impl IntoElement {
        let busy = self.busy();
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
            .when(self.copies_open, |view| {
                view.child(Self::line("Cc", people(1, "Cc recipients"), None, cx))
                    .child(Self::line("Bcc", people(2, "Bcc recipients"), None, cx))
            })
            .when(!self.inline, |view| {
                view.child(Self::line(
                    "Subject",
                    Input::new(&self.subject)
                        .appearance(false)
                        .aria_label("Subject")
                        .disabled(busy),
                    None,
                    cx,
                ))
            })
    }

    /// The message with everything about it above its text.
    pub(super) fn editor(&self, draft: &Draft, cx: &Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.fields(cx))
            .child(self.writing(draft, cx))
            .when(!draft.attachments.is_empty(), |view| {
                view.child(
                    div()
                        .flex_none()
                        .px(MARGIN)
                        .py_2()
                        .child(self.attachments(draft, cx)),
                )
            })
            .child(self.foot(cx))
    }

    /// The same where the window is short: the text has all of the height, as it does when one
    /// reads.
    pub(super) fn editor_beside(
        &self,
        draft: &Draft,
        lists: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .id("composer-fields")
                    .flex_none()
                    .w(px(330.))
                    .h_full()
                    .overflow_y_scroll()
                    .border_r_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().sidebar)
                    .when(!lists, |view| view.child(self.lists_button(cx)))
                    .child(self.fields(cx))
                    .when(!draft.attachments.is_empty(), |view| {
                        view.child(div().px(MARGIN).py_3().child(self.attachments(draft, cx)))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .max_w(super::SHEET)
                            .flex()
                            .flex_col()
                            .child(self.writing(draft, cx)),
                    )
                    .child(self.foot(cx)),
            )
    }

    /// The text, and a way to the earlier message that is sent below it.
    fn writing(&self, draft: &Draft, cx: &Context<Self>) -> impl IntoElement {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px_3()
                    .pt_2()
                    .child(self.text_area(cx)),
            )
            .when(!draft.content.quote.is_empty(), |view| {
                view.child(
                    div().flex_none().px(MARGIN).py_1().child(
                        Button::new("unfold-quote")
                            .outline()
                            .xsmall()
                            .icon(IconName::Ellipsis)
                            .accessibility_label("Show the quoted message")
                            .tooltip("The earlier message is sent below yours. Show and edit it")
                            .disabled(self.busy())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.unfold_quote(window, cx);
                            })),
                    ),
                )
            })
    }

    fn foot(&self, cx: &Context<Self>) -> impl IntoElement {
        div()
            .flex_none()
            .px_5()
            .py_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(self.actions(cx))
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
    pub(super) fn lists_button(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        div()
            .flex_none()
            .flex()
            .px_4()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("all-drafts")
                    .ghost()
                    .small()
                    .icon(IconName::ArrowLeft)
                    .label("All drafts")
                    .disabled(self.busy())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.flush(cx);
                        this.close_editor(window, cx);
                        this.status = "".into();
                    })),
            )
    }

    pub(super) fn placeholder(&self, cx: &Context<Self>) -> impl IntoElement {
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
