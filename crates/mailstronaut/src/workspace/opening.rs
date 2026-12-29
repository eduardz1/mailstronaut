//! Opening a message and showing its body, and links and pictures in it.

use crate::mailbox::Row;
use gpui::component::{WindowExt as _, button::ButtonVariant};
use gpui::{Context, Window};
use mailstronaut_core::mailto::Mailto;
use mailstronaut_mail::imap::FlagChange;
use std::{fmt::Write as _, sync::Arc};
use tokio_util::sync::CancellationToken;

use super::{Layout, ReaderMode, View, Workspace, entrance::Way, invitation, translate};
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
        if self.open.row.is_some() && self.view == View::Mail {
            self.forget_page();
            self.open.mode = ReaderMode::Text;
            self.html_reader
                .update(cx, crate::html_reader::HtmlReader::hide);
            self.mark_loaded(window, cx);
            self.text_reader
                .update(cx, |reader, cx| reader.focus(window, cx));
            cx.notify();
        }
    }

    /// Have no message open.
    pub(super) fn retire_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let covered = self.covers_list(Layout::of(window), cx);
        self.move_picker = None;
        self.text_reader
            .update(cx, |reader, cx| reader.set_value("", window, cx));
        let conversation = Self::conversation(&self.runtime, cx);
        let left = self.put_aside(conversation);
        self.read_gate.suppress();
        self.html_reader
            .update(cx, crate::html_reader::HtmlReader::leave);
        self.part(left, covered, window, cx);
    }

    pub(super) fn open(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        // The list may become smaller for the message, and its row stays in sight.
        self.list.update(cx, |list, cx| {
            let place = list.delegate().place(&row);
            if place.is_some() {
                crate::mailbox::follow_open(list);
            }
            crate::mailbox::choose(list, place, gpui::ScrollStrategy::Nearest, window, cx);
        });
        self.composer.update(cx, |composer, cx| composer.flush(cx));
        let way = self.way(&row, window, cx);
        let conversation = if matches!(way, Way::Within(_)) {
            self.open.conversation.clone()
        } else {
            Self::conversation(&self.runtime, cx)
        };
        if let Some(handle) = self.handle() {
            conversation.update(cx, |conversation, cx| {
                conversation.show(row.clone(), handle, window, cx);
            });
        }
        let left = self.put_aside(conversation);
        self.open.row = Some(row.clone());
        self.enter(way, left, window, cx);
        if self.covers_list(Layout::of(window), cx) && !self.answering(cx) {
            // The list is out of sight, and what one types is for the message.
            self.html_reader
                .update(cx, |reader, cx| reader.focus(window, cx));
        }
        let generation = self.open.generation;
        let revision = self.declaration.revision();
        self.read_gate.clicked(revision, generation);
        self.reset_move_picker(window, cx);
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
                let meeting = invitation::Meeting::of(&handle, &row, &message).await?;
                Ok::<_, mailstronaut_core::worker::Error>((
                    message, omitted, analysis, corrected, meeting,
                ))
            });
            cx.spawn_in(window, async move |this, cx| {
                let result = job.await;
                _ = this.update_in(cx, |this, window, cx| {
                    if generation != this.open.generation || revision != this.declaration.revision()
                    {
                        return;
                    }
                    match result {
                        Ok(Ok((message, omitted, analysis, corrected, meeting))) => {
                            this.open.meeting = meeting;
                            this.open.omitted = omitted;
                            this.open.analysis = analysis;
                            this.open.corrected = corrected;
                            let text = message.readable_text().unwrap_or_default();
                            let text = crate::mailbox::cells::display_text(&text);
                            this.open.reading = translate::Reading::of(&text);
                            this.text_reader
                                .update(cx, |reader, cx| reader.set_value(text, window, cx));
                            this.open.message = Some(Arc::new(message));
                            this.show_body(window, cx);
                        }
                        Ok(Err(error)) => this.say_instead(error.to_string(), cx),
                        Err(_) => this.say_instead("Message load interrupted.".into(), cx),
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
        let words = self.open.message.as_ref().is_some_and(|message| {
            let text = message.text.as_deref().unwrap_or_default();
            message.html.is_some() || !text.trim().is_empty()
        });
        if self.demo || words && self.has_page() {
            self.present_html(cx);
            return;
        }
        let encrypted = self
            .open
            .message
            .as_ref()
            .is_some_and(|message| message.status.encrypted_unsupported);
        let why = if encrypted {
            "This message is encrypted, and Mailstronaut cannot decrypt it."
        } else {
            "This message has no text."
        };
        self.say_instead(why.into(), cx);
        self.mark_loaded(window, cx);
    }

    /// Words of our own in the place of the message.
    fn say_instead(&mut self, words: String, cx: &mut Context<Self>) {
        self.open.mode = ReaderMode::Text;
        self.open.body = words;
        self.html_reader
            .update(cx, crate::html_reader::HtmlReader::hide);
    }

    pub(super) fn present_html(&mut self, cx: &mut Context<Self>) {
        if self.open.row.is_none() || !self.has_page() || self.view != View::Mail {
            return;
        }
        self.open.mode = ReaderMode::Html;
        let content = if self.demo {
            Arc::new(crate::html_worker::Content::Demo)
        } else if let WebImages::Loaded(content) = &self.open.web_images {
            content.clone()
        } else {
            let Some(message) = self.open.message.clone() else {
                return;
            };
            Arc::new(crate::html_worker::Content::Mail(message))
        };
        self.html_reader.update(cx, |reader, cx| {
            reader.show(content, self.open.generation, cx);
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
        if *epoch != self.open.generation
            || self.open.mode == ReaderMode::Text
            || self.view != View::Mail
        {
            return;
        }
        if matches!(event, crate::html_reader::Event::Failed(_)) {
            self.open.mode = ReaderMode::Text;
            self.open.unformatted = true;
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
        if let WebImages::Loading(cancel) = &self.open.web_images {
            cancel.cancel();
            self.open.web_images = WebImages::Left;
        }
    }

    /// Another page of the same message starts without its translation and its images.
    pub(super) fn forget_page(&mut self) {
        self.cancel_reader_requests();
        self.open.web_images = WebImages::Left;
        self.open.reading = translate::Reading::default();
    }

    /// Fetch the images this message shows from the web. Only a click leads here.
    pub(super) fn load_web_images(&mut self, window: &Window, cx: &mut Context<Self>) {
        let urls = self.html_reader.read(cx).web_images();
        let Some(message) = self.open.message.clone() else {
            return;
        };
        // Until its page is there, those of the message before are the ones on the screen.
        let early = self.html_reader.read(cx).holding();
        if early || urls.is_empty() || !matches!(self.open.web_images, WebImages::Left) {
            return;
        }
        let cancel = self.lifetime.child_token();
        self.open.web_images = WebImages::Loading(cancel.clone());
        let epoch = self.open.generation;
        let job = self
            .runtime
            .spawn(cancel.run_until_cancelled_owned(async move {
                mailstronaut_mail::web_images::load(&urls).await
            }));
        cx.spawn_in(window, async move |this, cx| {
            let images = job.await.ok().flatten().unwrap_or_default();
            _ = this.update_in(cx, |this, window, cx| {
                if epoch != this.open.generation {
                    return;
                }
                if images.is_empty() {
                    this.open.web_images = WebImages::Left;
                    say("The images could not be loaded.", window, cx);
                } else {
                    let content =
                        Arc::new(crate::html_worker::Content::WithWebImages(message, images));
                    this.open.web_images = WebImages::Loaded(content.clone());
                    if this.open.mode == ReaderMode::Html && this.view == View::Mail {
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
        if epoch != self.open.generation
            || self.view != View::Mail
            || self.open.mode != ReaderMode::Html
            || self.link_cancel.is_some()
            || self.open.row.is_none()
        {
            return;
        }
        if link.is_mail() {
            let account = self.open.row.as_ref().map(|row| row.account.clone());
            if let Some(link) = Mailto::parse(link.as_str()) {
                self.compose_link(link, account.as_deref(), window, cx);
            } else {
                say("This address cannot be used for a message.", window, cx);
            }
            return;
        }
        if let Some(claimed) = link.claims() {
            Self::ask_about_link(claimed.to_owned(), epoch, link.clone(), window, cx);
        } else {
            self.follow_link(epoch, link, window, cx);
        }
    }

    /// A link whose words name another site is how passwords are stolen, and also how newsletters
    /// count their readers.
    fn ask_about_link(
        claimed: String,
        epoch: u64,
        link: mailstronaut_render::Link,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (this, link) = (this.clone(), link.clone());
            dialog
                .confirm()
                .title("This link leads somewhere else")
                .description(format!(
                    "It says {claimed}, but opens {}",
                    link.as_str().chars().take(300).collect::<String>()
                ))
                .ok_text("Open anyway")
                .ok_variant(ButtonVariant::Secondary)
                .on_ok(move |_, window, cx| {
                    _ = this.update(cx, |this, cx| {
                        this.follow_link(epoch, link.clone(), window, cx);
                    });
                    true
                })
        });
    }

    fn follow_link(
        &mut self,
        epoch: u64,
        link: mailstronaut_render::Link,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // The question about it can be answered after another message was opened.
        if epoch != self.open.generation {
            return;
        }
        let cancel = self.lifetime.child_token();
        self.link_cancel = Some(cancel.clone());
        let work_cancel = cancel.clone();
        let job = self
            .runtime
            .spawn(async move { crate::link_portal::open(link, &work_cancel).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                // Opening another message ends it.
                if cancel.is_cancelled() {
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
            .open
            .message
            .as_ref()
            .is_some_and(|message| message.readable_text().is_some());
        if self
            .read_gate
            .take(self.declaration.revision(), self.open.generation, eligible)
        {
            self.mark_opened(window, cx);
        }
    }

    fn mark_opened(&mut self, window: &Window, cx: &Context<Self>) {
        self.mark_open(FlagChange::Seen, true, window, cx);
    }
}
