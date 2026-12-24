//! Opening a message and showing its body, and links and pictures in it.

use crate::conversation::Conversation;
use crate::mailbox::Row;
use gpui::{Context, Window};
use mailstronaut_core::mailto::Mailto;
use mailstronaut_mail::imap::FlagChange;
use std::{fmt::Write as _, sync::Arc};
use tokio_util::sync::CancellationToken;

use super::{Layout, ReaderMode, View, Workspace, invitation, translate};
use crate::notices::say;

/// Images on the web that the open message shows.
pub(super) enum WebImages {
    /// Not asked for, as with every message at first.
    Left,
    Loading(CancellationToken),
    Loaded(Arc<crate::html_worker::Content>),
}

impl Workspace {
    pub(super) fn focus_reader(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_some() && self.view == View::Mail {
            self.cancel_reader_requests();
            self.reader_mode = ReaderMode::Text;
            self.html_reader
                .update(cx, crate::html_reader::HtmlReader::hide);
            self.mark_loaded(window, cx);
            self.text_reader
                .update(cx, |reader, cx| reader.focus(window, cx));
            cx.notify();
        }
    }

    pub(super) fn retire_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.move_picker = None;
        self.text_reader
            .update(cx, |reader, cx| reader.set_value("", window, cx));
        self.conversation.update(cx, Conversation::clear);
        self.cancel_reader_requests();
        self.reading_generation = self.reading_generation.wrapping_add(1);
        self.html_reader
            .update(cx, crate::html_reader::HtmlReader::hide);
        self.opened_message = None;
        self.opened_omitted = None;
        self.opened_analysis = None;
        self.meeting = None;
        self.corrected_deadline = None;
        self.headers_open = false;
        self.read_gate.suppress();
        self.selected = None;
        self.body.clear();
    }

    pub(super) fn open(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        self.headers_open = false;
        if let Some(handle) = self.handle() {
            let another = self.conversation.update(cx, |conversation, cx| {
                conversation.show(row.clone(), handle, window, cx)
            });
            if another {
                self.page.set_offset(gpui::Point::default());
                self.facts.set_offset(gpui::Point::default());
            } else {
                let place = self.open_place(row.id, Layout::of(window), cx);
                self.page.scroll_to_top_of_item(place);
            }
        }
        // The list may become smaller for the message, and its row stays in sight.
        self.list.update(cx, |list, cx| {
            if let Some(place) = list.delegate().place(&row) {
                list.scroll_to_item(place, gpui::ScrollStrategy::Nearest, window, cx);
            }
        });
        self.composer.update(cx, |composer, cx| composer.flush(cx));
        self.cancel_reader_requests();
        self.reading_generation = self.reading_generation.wrapping_add(1);
        let generation = self.reading_generation;
        let revision = self.declaration.revision();
        self.read_gate.clicked(revision, generation);
        self.selected = Some(row.clone());
        self.reset_move_picker(window, cx);
        self.opened_message = None;
        self.html_reader
            .update(cx, crate::html_reader::HtmlReader::leave);
        self.body.clear();
        self.text_reader
            .update(cx, |reader, cx| reader.set_value("", window, cx));
        if self.demo {
            // A synthetic plain-text alternative; real messages use the MIME projection.
            let mut text = "A little more space for your mail.\n\nThis synthetic email has a native, read-only text alternative.\nTables, inline CSS and Unicode: Bonjour · Ciao · 世界.\n".to_owned();
            for line in 1..=120 {
                _ = writeln!(
                    text,
                    "\nSynthetic reader line {line:03} · Bonjour · Ciao · 世界."
                );
            }
            text.push_str("\nEnd of synthetic message · fin · 世界.");
            self.text_reader
                .update(cx, |reader, cx| reader.set_value(text, window, cx));
            self.body.clear();
            self.present_html(cx);
        } else if let Some(handle) = self.handle() {
            let job = self.runtime.spawn(async move {
                let message = handle.message(row.account.clone(), row.id).await?;
                let omitted = handle.omitted(row.account.clone(), row.id).await?;
                // A result from another version may not parse, and then it says nothing.
                let analysis = handle
                    .analysis_data(row.id)
                    .await?
                    .and_then(|data| serde_json::from_str(&data).ok());
                let corrected = handle
                    .deadline_correction(row.account.clone(), row.id)
                    .await?;
                let meeting = invitation::Meeting::of(&handle, &row.account, &message).await?;
                Ok::<_, mailstronaut_core::worker::Error>((
                    message, omitted, analysis, corrected, meeting,
                ))
            });
            cx.spawn_in(window, async move |this, cx| {
                let result = job.await;
                _ = this.update_in(cx, |this, window, cx| {
                    if generation != this.reading_generation
                        || revision != this.declaration.revision()
                    {
                        return;
                    }
                    match result {
                        Ok(Ok((message, omitted, analysis, corrected, meeting))) => {
                            this.meeting = meeting;
                            this.opened_omitted = omitted;
                            this.opened_analysis = analysis;
                            this.corrected_deadline = corrected;
                            let text = message.readable_text().unwrap_or_default();
                            let text = crate::mailbox::cells::display_text(&text);
                            this.reading = translate::Reading::of(&text);
                            this.text_reader
                                .update(cx, |reader, cx| reader.set_value(text, window, cx));
                            this.body.clear();
                            this.opened_message = Some(Arc::new(message));
                            this.show_body(window, cx);
                        }
                        Ok(Err(error)) => this.body = error.to_string(),
                        Err(_) => this.body = "Message load interrupted.".into(),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Every message with a body is shown by the same renderer, whether its sender wrote
    /// HTML or plain text.
    fn show_body(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.has_page() {
            self.present_html(cx);
            return;
        }
        self.reader_mode = ReaderMode::Text;
        self.body = if self
            .opened_message
            .as_ref()
            .is_some_and(|message| message.status.encrypted_unsupported)
        {
            "This message is encrypted, and Mailstronaut cannot decrypt it."
        } else {
            "This message has no text."
        }
        .into();
        self.mark_loaded(window, cx);
    }

    pub(super) fn present_html(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_none() || !self.has_page() || self.view != View::Mail {
            return;
        }
        self.reader_mode = ReaderMode::Html;
        let content = if self.demo {
            Arc::new(crate::html_worker::Content::Demo)
        } else if let WebImages::Loaded(content) = &self.web_images {
            content.clone()
        } else {
            let Some(message) = self.opened_message.clone() else {
                return;
            };
            Arc::new(crate::html_worker::Content::Mail(message))
        };
        self.html_reader.update(cx, |reader, cx| {
            reader.show(content, self.reading_generation, cx);
        });
        self.show_language(cx);
    }

    pub(super) fn html_event(
        &mut self,
        event: &crate::html_reader::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let crate::html_reader::Event::Link(epoch, link) = event {
            self.open_link(*epoch, link.clone(), window, cx);
            return;
        }
        let (crate::html_reader::Event::Ready(epoch) | crate::html_reader::Event::Failed(epoch)) =
            event
        else {
            return;
        };
        if *epoch != self.reading_generation
            || self.reader_mode == ReaderMode::Text
            || self.view != View::Mail
        {
            return;
        }
        if matches!(event, crate::html_reader::Event::Failed(_)) {
            self.reader_mode = ReaderMode::Text;
            self.unformatted = Some(self.reading_generation);
            self.html_reader
                .update(cx, crate::html_reader::HtmlReader::hide);
        }
        self.mark_loaded(window, cx);
        cx.notify();
    }

    pub(super) fn cancel_reader_requests(&mut self) {
        if let Some(cancel) = self.preview_cancel.take() {
            cancel.cancel();
        }
        if let Some(cancel) = self.link_cancel.take() {
            cancel.cancel();
        }
        if let WebImages::Loading(cancel) = &self.web_images {
            cancel.cancel();
        }
        self.web_images = WebImages::Left;
        self.reading = translate::Reading::default();
    }

    /// Fetch the images this message shows from the web. Only a click leads here.
    pub(super) fn load_web_images(&mut self, window: &Window, cx: &mut Context<Self>) {
        let urls = self.html_reader.read(cx).web_images();
        let Some(message) = self.opened_message.clone() else {
            return;
        };
        if urls.is_empty() || !matches!(self.web_images, WebImages::Left) {
            return;
        }
        let cancel = self.lifetime.child_token();
        self.web_images = WebImages::Loading(cancel.clone());
        let epoch = self.reading_generation;
        let job = self
            .runtime
            .spawn(cancel.run_until_cancelled_owned(async move {
                mailstronaut_mail::web_images::load(&urls).await
            }));
        cx.spawn_in(window, async move |this, cx| {
            let images = job.await.ok().flatten().unwrap_or_default();
            _ = this.update_in(cx, |this, window, cx| {
                if epoch != this.reading_generation {
                    return;
                }
                if images.is_empty() {
                    this.web_images = WebImages::Left;
                    say("The images could not be loaded.", window, cx);
                } else {
                    let content =
                        Arc::new(crate::html_worker::Content::WithWebImages(message, images));
                    this.web_images = WebImages::Loaded(content.clone());
                    if this.reader_mode == ReaderMode::Html && this.view == View::Mail {
                        this.html_reader
                            .update(cx, |reader, cx| reader.complete(content, cx));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn open_link(
        &mut self,
        epoch: u64,
        link: mailstronaut_render::Link,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if epoch != self.reading_generation
            || self.view != View::Mail
            || self.reader_mode != ReaderMode::Html
            || self.link_cancel.is_some()
            || self.selected.is_none()
        {
            return;
        }
        if link.is_mail() {
            let account = self.selected.as_ref().map(|row| row.account.clone());
            if let Some(link) = Mailto::parse(link.as_str()) {
                self.compose_link(link, account.as_deref(), window, cx);
            } else {
                say("This address cannot be used for a message.", window, cx);
            }
            return;
        }
        let revision = self.declaration.revision();
        let cancel = self.lifetime.child_token();
        self.link_cancel = Some(cancel.clone());
        let work_cancel = cancel.clone();
        let job = self
            .runtime
            .spawn(async move { crate::link_portal::open(link, &work_cancel).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                if cancel.is_cancelled()
                    || epoch != this.reading_generation
                    || revision != this.declaration.revision()
                {
                    return;
                }
                this.link_cancel = None;
                // A link that opens speaks for itself.
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => say(error, window, cx),
                    Err(_) => say("Browser request was interrupted.", window, cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn mark_loaded(&mut self, window: &Window, cx: &Context<Self>) {
        let eligible = self
            .opened_message
            .as_ref()
            .is_some_and(|message| message.readable_text().is_some());
        if self.read_gate.take(
            self.declaration.revision(),
            self.reading_generation,
            eligible,
        ) {
            self.mark_opened(window, cx);
        }
    }

    fn mark_opened(&mut self, window: &Window, cx: &Context<Self>) {
        self.mark_open(FlagChange::Seen, true, window, cx);
    }
}
