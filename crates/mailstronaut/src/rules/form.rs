//! The fields of one condition.

use gpui::component::{
    IconName, IndexPath,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    searchable_list::SearchableListItem,
    select::{Select, SelectEvent, SelectState},
};
use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, SharedString,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_config::Condition;

use super::{
    editor::Editor,
    words::{FIELDS, TESTS},
};

/// One line of a menu, known by its place.
#[derive(Clone)]
pub(super) struct Choice {
    place: usize,
    label: SharedString,
}

impl SearchableListItem for Choice {
    type Value = usize;
    fn title(&self) -> SharedString {
        self.label.clone()
    }
    fn value(&self) -> &usize {
        &self.place
    }
}

pub(super) type Menu = Entity<SelectState<Vec<Choice>>>;

pub(super) fn menu<T: Into<SharedString>>(
    labels: impl IntoIterator<Item = T>,
    chosen: usize,
    window: &mut Window,
    cx: &mut Context<Editor>,
) -> Menu {
    let labels = labels.into_iter().enumerate();
    let choices = labels.map(|(place, label)| Choice {
        place,
        label: label.into(),
    });
    let choices = choices.collect();
    cx.new(|cx| SelectState::new(choices, Some(IndexPath::new(chosen)), window, cx))
}

pub(super) fn chosen(menu: &Menu, cx: &App) -> usize {
    menu.read(cx).selected_value().copied().unwrap_or_default()
}

/// The last line of the menu of fields.
const HEADER: usize = FIELDS.len();

pub(super) struct Row {
    field: Menu,
    /// The name of a header that is none of the fields.
    header: Entity<InputState>,
    test: Menu,
    values: Entity<InputState>,
    /// What was there to begin with, and how it was written. A value can have a comma in it.
    before: (String, Vec<String>),
    _events: Vec<Subscription>,
}

impl Row {
    pub(super) fn new(
        condition: Option<&Condition>,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Self {
        let name = condition.map_or("subject", |condition| &condition.field);
        let known = FIELDS
            .iter()
            .position(|(field, _)| field.eq_ignore_ascii_case(name));
        let labels = FIELDS.iter().map(|(_, title)| *title);
        let field = menu(
            labels.chain(["Another header"]),
            known.unwrap_or(HEADER),
            window,
            cx,
        );
        let comparisons = TESTS.iter().map(|(_, words)| *words);
        let wanted = condition.map(|condition| (condition.test, condition.not));
        let way = TESTS.iter().position(|(way, _)| Some(*way) == wanted);
        let test = menu(comparisons, way.unwrap_or_default(), window, cx);
        let values = condition.map_or_else(Vec::new, |condition| condition.values.clone());
        let written = values.join(", ");
        let header = if known.is_none() { name } else { "" };
        let header = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(header.to_owned())
                .placeholder("X-Priority")
        });
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(written.clone())
                .placeholder("words, separated by commas")
        });
        let mut events: Vec<_> = [&header, &input]
            .map(|input| {
                cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.recount(cx);
                    }
                })
            })
            .into();
        events.extend([&field, &test].map(|menu| {
            cx.subscribe(menu, |this, _, _: &SelectEvent<Vec<Choice>>, cx| {
                this.recount(cx);
            })
        }));
        Self {
            field,
            header,
            test,
            values: input,
            before: (written, values),
            _events: events,
        }
    }

    /// None as long as something is missing.
    pub(super) fn condition(&self, cx: &App) -> Option<Condition> {
        let field = FIELDS.get(chosen(&self.field, cx)).map_or_else(
            || self.header.read(cx).value().trim().to_owned(),
            |(name, _)| (*name).to_owned(),
        );
        let text = self.values.read(cx).value();
        let values: Vec<_> = if text.as_ref() == self.before.0 {
            self.before.1.clone()
        } else {
            let some = text.split(',').map(str::trim);
            some.filter(|value| !value.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let ((way, not), _) = TESTS[chosen(&self.test, cx).min(TESTS.len() - 1)];
        (!field.is_empty() && !values.is_empty()).then_some(Condition {
            field,
            test: way,
            values,
            not,
        })
    }

    pub(super) fn render(
        &self,
        place: usize,
        alone: bool,
        cx: &Context<Editor>,
    ) -> impl IntoElement + use<> {
        let other = chosen(&self.field, cx) == HEADER;
        let select = |menu: &Menu, id: &'static str, label: &'static str| {
            Select::new(menu)
                .id((id, place))
                .accessibility_label(label)
                .menu_width(px(190.))
        };
        h_flex()
            .w_full()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .w(px(128.))
                    .flex_none()
                    .child(select(&self.field, "field", "Field")),
            )
            .when(other, |row| {
                row.child(
                    div()
                        .w(px(110.))
                        .flex_none()
                        .child(Input::new(&self.header).aria_label("Name of the header")),
                )
            })
            .child(
                div()
                    .w(px(150.))
                    .flex_none()
                    .child(select(&self.test, "test", "Comparison")),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(180.))
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.values).aria_label("Words, separated by commas"),
                        ),
                    )
                    .when(!alone, |row| {
                        row.child(
                            Button::new(("remove-condition", place))
                                .ghost()
                                .icon(IconName::Close)
                                .accessibility_label("Remove this condition")
                                .tooltip("Remove this condition")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_condition(place, cx);
                                })),
                        )
                    }),
            )
    }
}
