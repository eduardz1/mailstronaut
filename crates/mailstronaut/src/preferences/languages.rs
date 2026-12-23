//! The languages that mail can be translated from and to, in Settings.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use gpui::component::{
    ActiveTheme as _, Sizable as _,
    button::Button,
    label::Label,
    setting::{SettingField, SettingItem},
};
use gpui::{
    Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, Window,
    div, prelude::FluentBuilder as _,
};
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;

use crate::{
    languages::name,
    translation::{Translation, install::Language},
};

struct Work {
    arrived: Arc<AtomicU64>,
    cancel: CancellationToken,
}

/// What is being installed, and what went wrong.
pub struct Languages {
    runtime: Handle,
    known: Vec<Arc<Language>>,
    work: HashMap<String, Work>,
    failed: HashMap<String, String>,
}

impl Languages {
    pub fn new(runtime: Handle) -> Self {
        Self {
            runtime,
            known: Language::all().into_iter().map(Arc::new).collect(),
            work: HashMap::new(),
            failed: HashMap::new(),
        }
    }

    pub fn items(languages: &Entity<Self>, cx: &gpui::App) -> Vec<SettingItem> {
        languages
            .read(cx)
            .known
            .iter()
            .map(|language| {
                let (languages, language) = (languages.clone(), language.clone());
                SettingItem::new(
                    name(&language.code).to_owned(),
                    SettingField::render(move |_, _, cx| {
                        languages.update(cx, |languages, cx| {
                            languages.field(&language, cx).into_any_element()
                        })
                    }),
                )
                .keywords([
                    "translate",
                    "translation",
                    "language",
                    "model",
                    "install",
                ])
            })
            .collect()
    }

    fn field(&self, language: &Arc<Language>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let installed = Translation::shared(&self.runtime);
        let called = name(&language.code);
        let size = language.size(&installed);
        let work = self.work.get(&language.code);
        let state = match (work, self.failed.get(&language.code)) {
            (Some(work), _) => {
                let arrived = work.arrived.load(Ordering::Relaxed);
                format!("{} of {}", megabytes(arrived), megabytes(size))
            }
            (None, Some(problem)) => problem.clone(),
            (None, None) if size == 0 => "Installed".into(),
            (None, None) => megabytes(size),
        };
        let button = |verb: &'static str| {
            Button::new(verb)
                .small()
                .outline()
                .label(verb)
                .accessibility_label(format!("{verb} {called}"))
        };
        let target = language.clone();
        div()
            .id(language.code.clone())
            .flex()
            .items_center()
            .gap_3()
            .child(
                Label::new(state)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
            )
            .map(|view| {
                if work.is_some() {
                    view.child(
                        button("Cancel").on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(work) = this.work.remove(&target.code) {
                                work.cancel.cancel();
                            }
                            cx.notify();
                        })),
                    )
                } else if size > 0 {
                    view.child(button("Install").on_click(cx.listener(
                        move |this, _, window, cx| this.install(target.clone(), window, cx),
                    )))
                } else if language.removable(&installed) {
                    view.child(button("Remove").on_click(cx.listener(
                        move |this, _, window, cx| this.remove(target.clone(), window, cx),
                    )))
                } else {
                    view
                }
            })
    }

    fn install(&mut self, language: Arc<Language>, window: &Window, cx: &mut Context<Self>) {
        let work = Work {
            arrived: Arc::default(),
            cancel: CancellationToken::new(),
        };
        let (arrived, cancel) = (work.arrived.clone(), work.cancel.clone());
        self.failed.remove(&language.code);
        self.work.insert(language.code.clone(), work);
        let installed = Translation::shared(&self.runtime);
        let wanted = language.clone();
        let job =
            self.runtime
                .spawn(cancel.clone().run_until_cancelled_owned(async move {
                    wanted.install(&installed, &arrived).await
                }));
        cx.spawn_in(window, async move |this, cx| {
            // The number that arrived is looked at now and then, not at every piece.
            while !job.is_finished() {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                _ = this.update(cx, |_, cx| cx.notify());
            }
            let result = job.await;
            _ = this.update(cx, |this, cx| {
                if !cancel.is_cancelled() {
                    this.work.remove(&language.code);
                    this.finished(&language, result.ok().flatten(), cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn remove(&mut self, language: Arc<Language>, window: &Window, cx: &Context<Self>) {
        self.failed.remove(&language.code);
        let installed = Translation::shared(&self.runtime);
        let unwanted = language.clone();
        let job = self
            .runtime
            .spawn(async move { unwanted.remove(&installed).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| this.finished(&language, result.ok(), cx));
        })
        .detach();
    }

    fn finished(
        &mut self,
        language: &Language,
        result: Option<Result<(), mailstronaut_mail::download::Error>>,
        cx: &mut Context<Self>,
    ) {
        let problem = match result {
            Some(Ok(())) => None,
            Some(Err(error)) => Some(error.to_string()),
            None => Some("This was interrupted. Try again.".into()),
        };
        if let Some(problem) = problem {
            self.failed.insert(language.code.clone(), problem);
        }
        cx.notify();
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{} MB", bytes.div_ceil(1_000_000))
}
