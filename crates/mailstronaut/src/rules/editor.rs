//! The question what should happen to mail like some message.

mod folder;
mod view;

use std::{sync::Arc, time::Duration};

use gpui::component::{WindowExt as _, input::InputState, select::SelectEvent};
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Subscription, Task, Window};
use mailstronaut_config::{Account, Attention, Rule};
use mailstronaut_core::{mime::alike::Alike, store::folders::Folder, worker::Handle};
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;

use crate::{
    account_actions::Access,
    notices::sentence,
    preferences::{self, Preferences},
};
use folder::{Place, Places};
use form::{Menu, Row};

use super::form;

/// Mail is counted this long after the last key.
const PAUSE: Duration = Duration::from_millis(250);

/// The lines of the menu for attention.
const ATTENTION: [(&str, Option<Attention>); 3] = [
    ("Mailstronaut decides", None),
    ("Always", Some(Attention::Always)),
    ("Never", Some(Attention::Never)),
];

/// The rule is in the configuration.
pub struct Saved {
    pub account: Account,
    pub rule: Rule,
    /// It is for the mail that is there already, too.
    pub older: bool,
}

/// What the rule begins with.
pub enum Start {
    /// Mail like this message, and the folder it was moved to.
    Message(i64, Option<String>),
    Nothing,
    /// The rule at this place is changed.
    Rule(usize),
}

/// What it takes to look at mail and to change the server and the configuration.
#[derive(Clone)]
pub struct Tools {
    pub store: Handle,
    pub runtime: Arc<Runtime>,
    pub access: Access,
    pub preferences: Entity<Preferences>,
    pub cancel: CancellationToken,
    /// The name of the account, where there are several.
    pub label: Option<String>,
}

/// What is read just now.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Looking {
    Message,
    Inbox,
    Done,
}

pub struct Editor {
    tools: Tools,
    account: Account,
    /// The place of the rule that is changed.
    changed: Option<usize>,
    /// The place of a new one.
    before: Option<usize>,
    /// What the message has in common with others.
    alike: Vec<Alike>,
    /// Which of these it is about, or `alike.len()` for the conditions below.
    chosen: usize,
    rows: Vec<Row>,
    any: Menu,
    places: Places,
    new_folder: Entity<InputState>,
    /// Its name and marks. The rest of it is asked for above.
    draft: Rule,
    attention: Menu,
    /// Whether marks and attention are shown.
    more: bool,
    /// The subjects of what matches in the inbox, for each of `alike`.
    fitting: Vec<Vec<String>>,
    /// The same for the conditions.
    exact: Vec<String>,
    looking: Looking,
    pause: Task<()>,
    older: bool,
    saving: Option<Rule>,
    error: Option<String>,
    _events: Vec<Subscription>,
}

impl EventEmitter<Saved> for Editor {}

impl Editor {
    pub fn new(
        tools: Tools,
        account: Account,
        folders: Vec<Folder>,
        start: Start,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let changed = match start {
            Start::Rule(place) => Some(place),
            _ => None,
        };
        let rule = changed
            .and_then(|place| account.rules.get(place).cloned())
            .unwrap_or_default();
        let mut rows: Vec<_> = (rule.conditions.iter())
            .map(|condition| Row::new(Some(condition), window, cx))
            .collect();
        if rows.is_empty() {
            rows.push(Row::new(None, window, cx));
        }
        let any = form::menu(
            ["Match all of these", "Match any of these"],
            usize::from(rule.any),
            window,
            cx,
        );
        let place = ATTENTION
            .iter()
            .position(|(_, attention)| *attention == rule.attention);
        let attention = form::menu(
            ATTENTION.map(|(label, _)| label),
            place.unwrap_or_default(),
            window,
            cx,
        );
        let editable = tools.preferences.read(cx).editable();
        let places = Places::new(folders, editable, window, cx);
        if changed.is_some() {
            places.choose_wanted(rule.move_to.as_deref(), window, cx);
        }
        let new_folder =
            cx.new(|cx| InputState::new(window, cx).placeholder("Name of the new folder"));
        let events = vec![
            cx.subscribe(&any, |this, _, _: &SelectEvent<_>, cx| this.recount(cx)),
            cx.subscribe(&attention, |_, _, _: &SelectEvent<_>, cx| cx.notify()),
            cx.observe(&places.state, |_, _, cx| cx.notify()),
            cx.observe(&new_folder, |_, _, cx| cx.notify()),
            cx.subscribe_in(&tools.preferences, window, Self::preferences_changed),
        ];
        let mut this = Self {
            tools,
            account,
            changed,
            before: None,
            alike: Vec::new(),
            chosen: 0,
            rows,
            any,
            places,
            new_folder,
            attention,
            more: rule.mark_read || rule.star || rule.attention.is_some(),
            draft: rule,
            fitting: Vec::new(),
            exact: Vec::new(),
            looking: Looking::Done,
            pause: Task::ready(()),
            older: changed.is_none(),
            saving: None,
            error: None,
            _events: events,
        };
        if let Start::Message(message, folder) = start {
            this.ask_alike(message, folder, window, cx);
        } else {
            this.recount(cx);
        }
        this
    }

    pub const fn title(&self) -> &'static str {
        match (self.changed, self.looking) {
            (Some(_), _) => "Change this rule",
            (None, Looking::Message) => "Sort mail like this",
            (None, _) => "New rule",
        }
    }

    fn ask_alike(
        &mut self,
        message: i64,
        folder: Option<String>,
        window: &Window,
        cx: &Context<Self>,
    ) {
        self.looking = Looking::Message;
        let store = self.tools.store.clone();
        let (account, rules) = (self.account.id.clone(), self.account.rules.clone());
        let job = self
            .tools
            .runtime
            .spawn(async move { store.alike(account, message, rules).await });
        cx.spawn_in(window, async move |this, cx| {
            let found = job.await;
            _ = this.update_in(cx, |this, window, cx| {
                match found {
                    Ok(Ok((alike, before))) => (this.alike, this.before) = (alike, before),
                    _ => this.error = Some("Unable to read this message.".into()),
                }
                if let Some(folder) = folder {
                    this.places.choose(&Place::Folder(folder), window, cx);
                } else if let Some(Alike::Website(host)) = this.alike.first() {
                    let name = folder::name_for(host);
                    if this.places.choose_for(&name, window, cx) {
                        this.new_folder
                            .update(cx, |input, cx| input.set_value(name, window, cx));
                    }
                }
                this.recount(cx);
            });
        })
        .detach();
    }

    /// Whether the conditions are written out.
    const fn is_exact(&self) -> bool {
        self.chosen >= self.alike.len()
    }

    fn choose(&mut self, chosen: usize, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.alike.get(self.chosen).map(Alike::conditions);
        self.chosen = chosen;
        // Somebody who wants it more exactly begins with what was chosen.
        if self.is_exact()
            && let Some((conditions, any)) = before
        {
            self.rows = (conditions.iter())
                .map(|condition| Row::new(Some(condition), window, cx))
                .collect();
            self.any.update(cx, |menu, cx| {
                menu.set_selected_value(&usize::from(any), window, cx);
            });
        }
        self.recount(cx);
    }

    fn add_condition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rows.push(Row::new(None, window, cx));
        cx.notify();
    }

    pub(super) fn remove_condition(&mut self, place: usize, cx: &mut Context<Self>) {
        if self.rows.len() > 1 && place < self.rows.len() {
            self.rows.remove(place);
            self.recount(cx);
        }
    }

    /// The rules to count mail for: each choice, or what is written.
    fn asked(&self, cx: &App) -> Vec<Rule> {
        let rule = |(conditions, any)| Rule {
            conditions,
            any,
            ..Rule::default()
        };
        if !self.is_exact() {
            return self
                .alike
                .iter()
                .map(|alike| rule(alike.conditions()))
                .collect();
        }
        let conditions: Option<Vec<_>> = self.rows.iter().map(|row| row.condition(cx)).collect();
        let any = form::chosen(&self.any, cx) == 1;
        conditions
            .map(|conditions| rule((conditions, any)))
            .into_iter()
            .collect()
    }

    /// Look again at what matches in the inbox.
    pub(super) fn recount(&mut self, cx: &mut Context<Self>) {
        let (rules, exact) = (self.asked(cx), self.is_exact());
        self.error = None;
        // One count is enough for all choices.
        if !exact && self.fitting.len() == rules.len() {
            self.looking = Looking::Done;
            cx.notify();
            return;
        }
        self.looking = Looking::Inbox;
        self.exact.clear();
        cx.notify();
        if rules.is_empty() {
            self.looking = Looking::Done;
            self.pause = Task::ready(());
            return;
        }
        let pause = if exact { PAUSE } else { Duration::ZERO };
        let timer = cx.background_executor().timer(pause);
        let (store, runtime) = (self.tools.store.clone(), self.tools.runtime.clone());
        let account = self.account.id.clone();
        self.pause = cx.spawn(async move |this, cx| {
            timer.await;
            let job = runtime.spawn(async move { store.fitting(account, rules).await });
            let found = job.await;
            _ = this.update(cx, |this, cx| {
                this.looking = Looking::Done;
                match found {
                    Ok(Ok(found)) if exact => {
                        this.exact = found.into_iter().next().unwrap_or_default();
                    }
                    Ok(Ok(found)) => this.fitting = found,
                    _ => {}
                }
                cx.notify();
            });
        });
    }

    /// What matches in the inbox, for what is chosen now.
    fn found(&self) -> &[String] {
        if self.is_exact() {
            return &self.exact;
        }
        self.fitting.get(self.chosen).map_or(&[], Vec::as_slice)
    }

    /// The folder of the rule that is changed, if it is gone and no other was chosen.
    fn gone(&self, cx: &App) -> Option<&str> {
        let wanted = self.draft.move_to.as_deref();
        wanted.filter(|_| self.places.chosen(cx).is_none())
    }

    /// Mail that always needs attention is not read by itself.
    fn is_wanted(&self, cx: &App) -> bool {
        self.attention(cx) == Some(Attention::Always)
    }

    fn attention(&self, cx: &App) -> Option<Attention> {
        ATTENTION[form::chosen(&self.attention, cx).min(ATTENTION.len() - 1)].1
    }

    fn new_folder_name(&self, cx: &App) -> Option<String> {
        let name = self.new_folder.read(cx).value().trim().to_owned();
        (self.places.chosen(cx) == Some(Place::New) && !name.is_empty()).then_some(name)
    }

    /// The rule as it stands. None as long as something is missing.
    fn rule(&self, cx: &App) -> Option<Rule> {
        let place = if self.is_exact() { 0 } else { self.chosen };
        let mut rule = self.asked(cx).into_iter().nth(place)?;
        rule.move_to = match self.places.chosen(cx) {
            None if self.gone(cx).is_some() => return None,
            None | Some(Place::Inbox) => None,
            Some(Place::New) => Some(self.new_folder_name(cx)?),
            Some(Place::Folder(name)) => Some(self.places.wanted(&name)),
        };
        rule.name.clone_from(&self.draft.name);
        rule.mark_read = self.draft.mark_read && !self.is_wanted(cx);
        rule.star = self.draft.star;
        rule.attention = self.attention(cx);
        let acts =
            rule.move_to.is_some() || rule.mark_read || rule.star || rule.attention.is_some();
        acts.then_some(rule)
    }

    /// The folder has to be there before mail is sent to it.
    fn save(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(rule) = self.rule(cx).filter(|_| self.saving.is_none()) else {
            return;
        };
        self.error = None;
        self.saving = Some(rule);
        cx.notify();
        let Some(name) = self.new_folder_name(cx) else {
            return self.write(window, cx);
        };
        let Tools {
            store,
            runtime,
            access,
            cancel,
            ..
        } = self.tools.clone();
        let account = self.account.clone();
        let job = runtime
            .spawn(async move { access.create_folder(&store, &account, &name, &cancel).await });
        cx.spawn_in(window, async move |this, cx| {
            let made = job.await;
            _ = this.update_in(cx, |this, window, cx| match made {
                Ok(Ok(())) => this.write(window, cx),
                Ok(Err(error)) => {
                    let why = sentence(&error);
                    this.fail(format!("Unable to create the folder. {why}"), cx);
                }
                Err(_) => this.fail("Creating the folder was interrupted.".into(), cx),
            });
        })
        .detach();
    }

    fn write(&self, window: &Window, cx: &mut Context<Self>) {
        let Some(rule) = self.saving.clone() else {
            return;
        };
        let mut rules = self.account.rules.clone();
        match self.changed.and_then(|place| rules.get_mut(place)) {
            Some(changed) => *changed = rule,
            // Behind another one that takes the same mail it would do nothing.
            None => rules.insert(self.before.unwrap_or(rules.len()).min(rules.len()), rule),
        }
        let account = self.account.id.clone();
        self.tools.preferences.update(cx, |preferences, cx| {
            preferences.save_rules(account, &rules, window, cx);
        });
    }

    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.saving = None;
        self.error = Some(error);
        cx.notify();
    }

    fn preferences_changed(
        &mut self,
        preferences: &Entity<Preferences>,
        event: &preferences::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving.is_none() {
            return;
        }
        match event {
            preferences::Event::Saved(_) => {
                if let Some(rule) = self.saving.take() {
                    cx.emit(Saved {
                        account: self.account.clone(),
                        rule,
                        older: self.older && !self.found().is_empty(),
                    });
                    window.close_dialog(cx);
                }
            }
            preferences::Event::Changed => {
                let error = preferences.update(cx, |preferences, _| preferences.take_error());
                if let Some(error) = error {
                    self.fail(sentence(&error), cx);
                }
            }
        }
    }
}
