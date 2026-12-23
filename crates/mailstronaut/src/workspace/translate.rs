//! Reading the open message in another language, on the same page.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    label::Label,
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
};

use super::{ReaderMode, Workspace};
use crate::notices::say;
use crate::{html_worker::Content, languages::name, translation::Translation};

/// What is known about the language of the open message.
#[derive(Default)]
pub(super) struct Reading {
    language: Option<&'static str>,
    translated: Option<Translated>,
}

/// A translation, complete or in progress.
struct Translated {
    to: String,
    subject: String,
    texts: Arc<Vec<Vec<String>>>,
    working: bool,
    /// Whether the page shows it, rather than what the sender wrote.
    shown: bool,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Translated {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Reading {
    pub(super) fn of(text: &str) -> Self {
        Self {
            language: mailstronaut_models::translate::language(text),
            translated: None,
        }
    }

    /// The subject in the language on the page.
    pub(super) fn subject(&self) -> Option<&str> {
        self.translated
            .as_ref()
            .filter(|translated| translated.shown && !translated.subject.is_empty())
            .map(|translated| translated.subject.as_str())
    }
}

/// Everything a translation thread has to say.
enum Progress {
    Subject(String),
    Texts(Vec<Vec<String>>),
    Finished,
    Failed,
}

impl Workspace {
    fn translation(&self) -> Option<Arc<Translation>> {
        (!self.demo && self.reader_mode == ReaderMode::Html && self.body.is_empty())
            .then(|| Translation::shared(self.runtime.handle()))
    }

    /// The language of the open message, and those it can be read in, the preferred one first.
    pub(super) fn readable_in(&self) -> Option<(&'static str, Vec<String>)> {
        let from = self.reading.language?;
        let mut targets = self.translation()?.targets(from);
        let preferred = self
            .declaration
            .active()
            .map(|config| crate::translation::reading_language(config))?;
        // Stable, so the others stay in their order.
        targets.sort_by_key(|to| *to != preferred);
        (!targets.is_empty()).then_some((from, targets))
    }

    /// Whether the line about the language of the message is there. Mail in the reader's own
    /// language has none.
    pub(super) fn offers_translation(&self) -> bool {
        self.reading.translated.is_some()
            || self.declaration.active().is_some_and(|config| {
                self.reading.language != Some(crate::translation::reading_language(config).as_str())
            })
    }

    /// One line above the message: which language it is in, and a way to read it in another.
    pub(super) fn translate_line(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let (from, targets) = self.readable_in()?;
        let translated = self.reading.translated.as_ref();
        if !self.offers_translation() {
            return None;
        }
        let shown = translated.filter(|translated| translated.shown);
        let words = match shown {
            Some(translated) if translated.working => {
                format!("Translating to {}…", name(&translated.to))
            }
            Some(_) => format!(
                "Translated from {} on this computer. It can contain mistakes.",
                name(from)
            ),
            None => format!("This message is in {}.", name(from)),
        };
        let first = translated.map_or_else(|| targets[0].clone(), |known| known.to.clone());
        let others: Vec<String> = targets.into_iter().filter(|to| *to != first).collect();
        let button = if shown.is_some() {
            Button::new("show-original")
                .label("Show original")
                .on_click(cx.listener(|this, _, _, cx| this.show_original(cx)))
        } else {
            Button::new("translate")
                .label(format!("Translate to {}", name(&first)))
                .tooltip("Alt+T")
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.translate_to(&first, window, cx);
                }))
        };
        let workspace = cx.entity().downgrade();
        Some(
            div()
                .flex_none()
                .mx_6()
                .my_3()
                .pl_3()
                .pr_1()
                .py_1()
                .flex()
                .items_center()
                .gap_2()
                .rounded(cx.theme().radius)
                .bg(cx.theme().muted)
                .child(
                    Icon::new(AssetIcon::Languages)
                        .small()
                        .flex_none()
                        .text_color(cx.theme().muted_foreground),
                )
                .child(
                    div()
                        .id("message-language")
                        .role(Role::Note)
                        .aria_label(words.clone())
                        .flex_1()
                        .min_w_0()
                        .child(Label::new(words).truncate().text_sm().font_medium()),
                )
                .child(button.ghost().small())
                .when(!others.is_empty(), |view| {
                    view.child(
                        Button::new("translate-other")
                            .ghost()
                            .small()
                            .icon(AssetIcon::ChevronDown)
                            .accessibility_label("Translate to another language")
                            .tooltip("Translate to another language")
                            .dropdown_menu(move |menu, _, _| {
                                others.iter().fold(menu, |menu, to| {
                                    let (workspace, to) = (workspace.clone(), to.clone());
                                    menu.item(PopupMenuItem::new(name(&to).to_owned()).on_click(
                                        move |_, window, cx| {
                                            _ = workspace.update(cx, |this, cx| {
                                                this.translate_to(&to, window, cx);
                                            });
                                        },
                                    ))
                                })
                            }),
                    )
                }),
        )
    }

    /// Alt+T: read the message in the other language, and back.
    pub(super) fn toggle_translation(
        &mut self,
        _: &super::Translate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let translated = self.reading.translated.as_ref();
        if translated.is_some_and(|translated| translated.shown) {
            self.show_original(cx);
        } else if let Some(to) = translated
            .map(|translated| translated.to.clone())
            .or_else(|| Some(self.readable_in()?.1.remove(0)))
        {
            self.translate_to(&to, window, cx);
        }
    }

    fn show_original(&mut self, cx: &mut Context<Self>) {
        if let Some(translated) = &mut self.reading.translated {
            translated.shown = false;
        }
        self.show_language(cx);
    }

    /// Bring the page in line with what was asked for.
    pub(super) fn show_language(&self, cx: &mut Context<Self>) {
        let texts = self
            .reading
            .translated
            .as_ref()
            .filter(|translated| translated.shown)
            .map(|translated| translated.texts.clone());
        self.html_reader
            .update(cx, |reader, cx| reader.translate(texts, cx));
        cx.notify();
    }

    pub(super) fn translate_to(&mut self, to: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(translated) = &mut self.reading.translated
            && translated.to == to
        {
            translated.shown = true;
            self.show_language(cx);
            return;
        }
        let (Some(from), Some(models), Some(message), Some(row)) = (
            self.reading.language,
            self.translation(),
            self.opened_message.clone(),
            &self.selected,
        ) else {
            return;
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        self.reading.translated = Some(Translated {
            to: to.to_owned(),
            subject: String::new(),
            texts: Arc::default(),
            working: true,
            shown: true,
            cancelled: cancelled.clone(),
        });
        self.show_language(cx);
        let run = cancelled.clone();
        let (subject, to) = (row.subject.clone(), to.to_owned());
        let (sender, progress) = async_channel::unbounded();
        // Reading the page needs as much stack as showing it does.
        let started = std::thread::Builder::new()
            .name("mailstronaut-translate".into())
            .stack_size(mailstronaut_render::LAYOUT_STACK)
            .spawn(move || {
                let direction = (from, to.as_str());
                let work = || {
                    let subject = models.text(direction, subject, &cancelled)?;
                    _ = sender.send_blocking(Progress::Subject(subject));
                    let passages = Content::Mail(message)
                        .passages()
                        .ok_or(mailstronaut_models::Error::Input)?;
                    models.passages(
                        direction,
                        crate::translation::pieces(passages),
                        &cancelled,
                        |texts| _ = sender.send_blocking(Progress::Texts(texts)),
                    )
                };
                let end = match work() {
                    Ok(()) => Progress::Finished,
                    Err(_) => Progress::Failed,
                };
                _ = sender.send_blocking(end);
            });
        if started.is_err() {
            self.reading.translated = None;
            self.show_language(cx);
            say("The message could not be translated.", window, cx);
            return;
        }
        let generation = self.reading_generation;
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(step) = progress.recv().await {
                let known = this.update_in(cx, |this, window, cx| {
                    generation == this.reading_generation && this.translated(&run, step, window, cx)
                });
                if !matches!(known, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Take over a step of one `run`, unless another language was asked for since. Returns
    /// whether more can follow.
    fn translated(
        &mut self,
        run: &Arc<AtomicBool>,
        step: Progress,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(translated) = self
            .reading
            .translated
            .as_mut()
            .filter(|translated| Arc::ptr_eq(&translated.cancelled, run))
        else {
            return false;
        };
        match step {
            Progress::Subject(subject) => translated.subject = subject,
            Progress::Texts(texts) => Arc::make_mut(&mut translated.texts).extend(texts),
            Progress::Finished => {
                translated.working = false;
                cx.notify();
                return false;
            }
            Progress::Failed => {
                self.reading.translated = None;
                self.show_language(cx);
                say("The message could not be translated.", window, cx);
                return false;
            }
        }
        if translated.shown {
            self.show_language(cx);
        }
        true
    }
}
