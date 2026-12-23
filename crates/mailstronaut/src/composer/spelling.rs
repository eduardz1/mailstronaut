//! Misspelled words are underlined while a message is written. The Kit draws them and shows the
//! corrections on a right click; the installed dictionaries say which they are.

use std::{cell::RefCell, ops::Range, path::PathBuf, rc::Rc};

use gpui::{App, Context, SharedString, component::input::SpellChecker};
use mailstronaut_config::Spelling as Settings;
use mailstronaut_spelling::{Speller, directories, installed};

use super::Composer;

#[derive(Default)]
pub(super) struct Spelling {
    settings: Option<Settings>,
    speller: Option<Rc<RefCell<Speller>>>,
}

struct Checker(Rc<RefCell<Speller>>);

impl SpellChecker for Checker {
    fn misspelled_words(&self, text: &str, _: &App) -> Vec<Range<usize>> {
        self.0.borrow_mut().misspelled(text)
    }

    fn guesses(&self, word: &str, _: &App) -> Vec<SharedString> {
        let guesses = self.0.borrow().guesses(word);
        guesses.into_iter().map(Into::into).collect()
    }

    fn learn(&self, word: &str, _: &mut App) {
        if self.0.borrow_mut().learn(word).is_err() {
            eprintln!("Unable to remember a word for the next start.");
        }
    }
}

/// The words the user added, next to the mail.
fn own_words() -> Option<PathBuf> {
    let directories = directories::BaseDirs::new()?;
    Some(directories.data_local_dir().join("mailstronaut/words.txt"))
}

impl Composer {
    /// Read the dictionaries `settings` ask for, away from the window.
    pub(super) fn load_spelling(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        if self.spelling.settings.as_ref() == Some(settings) {
            return;
        }
        self.spelling.settings = Some(settings.clone());
        if !settings.enabled {
            self.spelling.speller = None;
            self.show_spelling(cx);
            return;
        }
        let expected = settings.clone();
        let chosen = settings.dictionaries.clone();
        let loading = self.runtime.spawn_blocking(move || {
            let mut found = installed(&directories());
            if let Some(chosen) = chosen {
                found.retain(|dictionary| chosen.contains(&dictionary.name));
            }
            Speller::load(&found, own_words())
        });
        cx.spawn(async move |this, cx| {
            let Ok(speller) = loading.await else { return };
            _ = this.update(cx, |this, cx| {
                if this.spelling.settings.as_ref() == Some(&expected) {
                    this.spelling.speller =
                        (!speller.is_empty()).then(|| Rc::new(RefCell::new(speller)));
                    this.know_people(cx);
                    this.show_spelling(cx);
                }
            });
        })
        .detach();
    }

    fn show_spelling(&self, cx: &mut Context<Self>) {
        let checker = || {
            let speller = self.spelling.speller.clone()?;
            Some(Rc::new(Checker(speller)) as Rc<dyn SpellChecker>)
        };
        self.body
            .update(cx, |body, cx| body.set_spell_checker(checker(), cx));
        self.subject
            .update(cx, |subject, cx| subject.set_spell_checker(checker(), cx));
    }

    /// The names of the people the open message is from and to are not misspelled.
    pub(super) fn know_people(&self, cx: &mut Context<Self>) {
        let (Some(speller), Some(draft)) = (&self.spelling.speller, &self.draft) else {
            return;
        };
        let content = &draft.content;
        let people = [&content.to, &content.cc, &content.bcc];
        let own = self.identities.iter().map(|identity| &identity.from);
        let changed = speller
            .borrow_mut()
            // What a subject begins with is no name, and no mistake either.
            .set_names(
                people
                    .into_iter()
                    .chain(own)
                    .map(String::as_str)
                    .chain(["Re Fwd"]),
            );
        if changed {
            self.show_spelling(cx);
        }
    }
}
