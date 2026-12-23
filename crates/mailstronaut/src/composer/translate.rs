//! Turn what was written into another language, as one step of Undo.

use std::{ops::Range, sync::atomic::AtomicBool};

use gpui::assets::IconName as AssetIcon;
use gpui::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu as _, PopupMenuItem},
};
use gpui::{Context, IntoElement, ParentElement as _, Window, div};
use mailstronaut_mail::rich::{Edits, MARKS, Style, Styles};
use mailstronaut_models::translate::{Piece, language};

use super::Composer;
use crate::{languages::name, translation::Translation};

/// The lines to translate: those selected, or all above the signature that are not quoted.
fn lines(text: &str, selection: &Range<usize>) -> Vec<Range<usize>> {
    let within = if selection.is_empty() {
        0..text.find("\n-- \n").unwrap_or(text.len())
    } else {
        selection.clone()
    };
    let mut lines = Vec::new();
    let mut start = within.start;
    for line in text[within].split_inclusive('\n') {
        let content = line.trim_end_matches('\n');
        // The line that introduces a quotation names its author and date.
        let introduces = content.ends_with(':') && text[start + line.len()..].starts_with('>');
        if !content.trim().is_empty() && !content.starts_with('>') && !introduces {
            lines.push(start..start + content.len());
        }
        start += line.len();
    }
    lines
}

/// A line in the runs its formatting makes.
fn runs(text: &str, line: &Range<usize>, styles: &Styles) -> Vec<(String, Style)> {
    let mut runs = Vec::new();
    let mut from = line.start;
    for (range, style) in styles.iter() {
        let (start, end) = (range.start.max(from), range.end.min(line.end));
        if start >= end {
            continue;
        }
        if from < start {
            runs.push((text[from..start].to_owned(), Style::default()));
        }
        runs.push((text[start..end].to_owned(), style));
        from = end;
    }
    if from < line.end {
        runs.push((text[from..line.end].to_owned(), Style::default()));
    }
    runs
}

impl Composer {
    /// A menu of the languages that this text can be translated to, if any model is installed.
    pub(super) fn translate_button(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let models = Translation::shared(self.runtime.handle());
        if models.directions().is_empty() {
            return None;
        }
        let composer = cx.entity().downgrade();
        Some(
            div().child(
                Button::new("translate-draft")
                    .ghost()
                    .small()
                    .icon(AssetIcon::Languages)
                    .accessibility_label("Translate what you wrote")
                    .tooltip("Translate what you wrote")
                    .disabled(self.busy())
                    .dropdown_menu(move |menu, _, cx| {
                        // Only now, because it reads the whole text.
                        let (from, targets) = composer
                            .upgrade()
                            .and_then(|composer| {
                                let from = language(&composer.read(cx).own_text(cx))?;
                                Some((from, models.targets(from)))
                            })
                            .unwrap_or_default();
                        if targets.is_empty() {
                            let reason = if from.is_empty() {
                                "Write a sentence first".to_owned()
                            } else {
                                format!("No model for {} is installed", name(from))
                            };
                            return menu.item(PopupMenuItem::new(reason).disabled(true));
                        }
                        targets.into_iter().fold(menu, |menu, to| {
                            let composer = composer.clone();
                            let label = format!("{} to {}", name(from), name(&to));
                            menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                _ = composer.update(cx, |this, cx| {
                                    this.translate(from, to.clone(), window, cx);
                                });
                            }))
                        })
                    }),
            ),
        )
    }

    fn own_text(&self, cx: &gpui::App) -> String {
        let Some(draft) = &self.draft else {
            return String::new();
        };
        let text = &draft.content.body;
        let selection = self.body.read(cx).selected_range();
        lines(text, &selection)
            .into_iter()
            .map(|line| &text[line])
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn translate(
        &mut self,
        from: &'static str,
        to: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = &self.draft else {
            return;
        };
        let models = Translation::shared(self.runtime.handle());
        let text = draft.content.body.clone();
        let lines = lines(&text, &self.body.read(cx).selected_range());
        let runs: Vec<Vec<(String, Style)>> = lines
            .iter()
            .map(|line| runs(&text, line, &draft.content.styles))
            .collect();
        let passages = runs
            .iter()
            .map(|runs| {
                let pieces = runs.iter().map(|(text, _)| Piece {
                    text: text.clone(),
                    link: false,
                });
                pieces.collect()
            })
            .collect();
        self.status = "Translating…".into();
        self.error = None;
        cx.notify();
        let id = draft.id.clone();
        let job = self.runtime.spawn_blocking(move || {
            let mut written = Vec::new();
            let running = AtomicBool::new(false);
            models
                .passages((from, &to), passages, &running, |texts| {
                    written.extend(texts);
                })
                .map(|()| written)
        });
        cx.spawn_in(window, async move |this, cx| {
            let written = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                let same = this
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.id == id && draft.content.body == text);
                this.status = "".into();
                match written {
                    Ok(Ok(written)) if same => {
                        this.use_translation(&lines, &runs, &written, window, cx);
                    }
                    // Somebody went on writing, which counts for more.
                    Ok(Ok(_)) => this.status = "The text changed and was not translated.".into(),
                    _ => this.error = Some("The text could not be translated.".into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn use_translation(
        &mut self,
        lines: &[Range<usize>],
        runs: &[Vec<(String, Style)>],
        written: &[Vec<String>],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edits: Edits = lines
            .iter()
            .zip(written)
            .map(|(line, texts)| (line.clone(), texts.concat()))
            .collect();
        self.change_text(&edits, window, cx);
        let Some(draft) = &mut self.draft else { return };
        // Each run is somewhere else now, and looks as it did.
        let mut shift = 0_isize;
        for ((line, runs), texts) in lines.iter().zip(runs).zip(written) {
            let mut at = line.start.saturating_add_signed(shift);
            for ((_, style), text) in runs.iter().zip(texts) {
                let words = at + (text.len() - text.trim_start().len())..at + text.trim_end().len();
                for (mark, _) in MARKS {
                    if style.has(mark) && !words.is_empty() {
                        draft.content.styles.mark(&words, mark, true);
                    }
                }
                at += text.len();
            }
            shift = at.cast_signed() - line.end.cast_signed();
        }
        self.keep_styles(cx);
        self.status = "Translated.".into();
    }
}

#[cfg(test)]
mod tests {
    use mailstronaut_mail::rich::Mark;

    use super::*;

    #[test]
    fn the_signature_quotes_and_empty_lines_are_left_alone() {
        let text = "Hello,\n\n- one\nBob wrote:\n> quoted\n\n-- \nAlice";
        let shown = |selection: Range<usize>| -> Vec<&str> {
            lines(text, &selection)
                .into_iter()
                .map(|line| &text[line])
                .collect()
        };
        assert_eq!(shown(3..3), ["Hello,", "- one"]);
        assert_eq!(shown(8..11), ["- o"]);
    }

    #[test]
    fn a_line_is_cut_where_its_formatting_changes() {
        let text = "See the deadline now";
        let mut styles = Styles::default();
        styles.mark(&(8..16), Mark::Bold, true);
        let runs = runs(text, &(0..text.len()), &styles);
        let words: Vec<&str> = runs.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(words, ["See the ", "deadline", " now"]);
        assert!(runs[1].1.has(Mark::Bold) && !runs[2].1.has(Mark::Bold));
    }
}
