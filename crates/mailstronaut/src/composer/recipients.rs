//! People offered under a recipient field while it is typed in.

use std::sync::Arc;

use gpui::component::{
    ActiveTheme as _, IndexPath,
    input::{Input, InputState},
    label::Label,
    list::{ListDelegate, ListItem, ListState},
};
use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    KeyBinding, ParentElement as _, SharedString, Styled as _, Task, Window, div,
    prelude::FluentBuilder as _,
};
use mailstronaut_core::people::{self, Person};

/// As many as can be taken in at a glance.
const MOST_SHOWN: usize = 6;

gpui::actions!(
    mailstronaut,
    [
        #[derive(Eq)]
        /// Take the highlighted person as the recipient, or move on to the next field.
        AcceptRecipient
    ]
);

pub(super) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("tab", AcceptRecipient, Some("Recipients"))]);
}

/// The people matching one field's text. The field stays free text: this only helps type it.
pub(super) struct Suggestions {
    input: Entity<InputState>,
    people: Arc<[Person]>,
    found: Vec<Person>,
    selected: Option<IndexPath>,
    /// The text and cursor `found` belongs to. Typing can run ahead of the search.
    searched: (SharedString, usize),
}

impl Suggestions {
    /// Find the people for the present text. Whether the first may be offered for Enter and Tab,
    /// which never replace a whole address.
    fn search(&mut self, cx: &App) -> bool {
        let input = self.input.read(cx);
        let (text, cursor) = (input.value(), input.cursor());
        self.found = people::matching(&self.people, &text, cursor, MOST_SHOWN);
        let complete = people::complete(&text, cursor);
        self.searched = (text, cursor);
        !self.found.is_empty() && !complete
    }

    /// Whether Tab takes a person, for the text as it is now rather than as last searched.
    fn ready(&mut self, cx: &App) -> bool {
        let input = self.input.read(cx);
        if self.searched != (input.value(), input.cursor()) {
            self.selected = self.search(cx).then(|| IndexPath::new(0));
        }
        self.selected.is_some()
    }

    pub(super) fn set_people(&mut self, people: Arc<[Person]>) {
        self.people = people;
    }
}

impl ListDelegate for Suggestions {
    type Item = ListItem;

    fn perform_search(
        &mut self,
        _: &str,
        window: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        if self.search(cx) {
            cx.defer_in(window, |list, window, cx| {
                if !list.delegate().found.is_empty() {
                    list.set_selected_index(Some(IndexPath::new(0)), window, cx);
                    cx.notify();
                }
            });
        }
        Task::ready(())
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.found.len()
    }

    fn render_item(
        &mut self,
        index: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let person = self.found.get(index.row)?;
        let address = SharedString::from(person.address.clone());
        Some(
            ListItem::new(index)
                .accessibility_label(person.mailbox())
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .gap_2()
                        .text_sm()
                        .when_some(person.name.clone(), |row, name| {
                            row.child(Label::new(name).flex_none().max_w_2_3().truncate())
                        })
                        .child(
                            Label::new(address)
                                .min_w_0()
                                .truncate()
                                .when(person.name.is_some(), |label| {
                                    label.text_color(cx.theme().muted_foreground)
                                }),
                        ),
                ),
        )
    }

    fn set_selected_index(
        &mut self,
        index: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = index;
    }

    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(person) = self
            .selected
            .take()
            .and_then(|index| self.found.get(index.row))
            .cloned()
        else {
            return;
        };
        self.found.clear();
        self.input.update(cx, |input, cx| {
            let (text, cursor) = (input.value(), input.cursor());
            // A row still on screen from earlier text must not add someone else.
            if people::matching(std::slice::from_ref(&person), &text, cursor, 1).is_empty() {
                return;
            }
            let (text, cursor) = people::choose(&text, cursor, &person);
            input.replace_all(text, window, cx);
            input.set_selected_range(cursor..cursor, cx);
        });
    }

    fn cancel(&mut self, _: &mut Window, _: &mut Context<ListState<Self>>) {
        self.found.clear();
        self.selected = None;
    }
}

pub(super) type List = Entity<ListState<Suggestions>>;

pub(super) fn list<T>(
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<T>,
) -> List {
    let suggestions = Suggestions {
        input: input.clone(),
        people: Arc::default(),
        found: Vec::new(),
        selected: None,
        searched: Default::default(),
    };
    cx.new(|cx| ListState::new(suggestions, window, cx))
}

/// A recipient field with its suggestions. Tab takes the highlighted one, as Enter does.
pub(super) fn field(
    input: &Entity<InputState>,
    list: &List,
    name: &'static str,
    disabled: bool,
) -> impl IntoElement {
    let (state, accepting) = (input.clone(), list.clone());
    div()
        .w_full()
        .key_context("Recipients")
        .on_action(move |_: &AcceptRecipient, window, cx| {
            let ready = state.focus_handle(cx).is_focused(window)
                && accepting.update(cx, |list, cx| list.delegate_mut().ready(cx));
            if ready {
                accepting.update(cx, |list, cx| {
                    list.delegate_mut().confirm(false, window, cx);
                    cx.notify();
                });
            } else {
                cx.propagate();
            }
        })
        .child(
            Input::new(input)
                .appearance(false)
                .aria_label(name)
                .disabled(disabled)
                .list(list),
        )
}
