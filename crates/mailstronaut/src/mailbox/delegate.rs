//! How the list draws its rows and headings.

use std::time::Instant;

use gpui::assets::IconName as AssetIcon;
use gpui::base::{SelectionKey, StyledExt};
use gpui::component::{
    ActiveTheme as _, Icon, IndexPath, Sizable as _,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle},
    label::Label,
    list::{ListDelegate, ListItem, ListState},
    menu::ContextMenuExt as _,
};
use gpui::{
    App, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use super::{
    Row, Rows, Shape,
    cells::{Due, HOVERED, row_menu},
    dates::{due_brief, due_label, mailbox_today, short_date},
    shape::{Beside, margin},
    stage::{SIDE, glint, line},
};
use crate::{
    countdown::{self, Nearness},
    scene::Scene,
};

fn show_all_button(show_all: super::ShowAll) -> Button {
    Button::new("show-all-priority")
        .ghost()
        .xsmall()
        .label("Show all")
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            show_all(window, cx);
        })
}

impl Rows {
    /// What a row says of itself. One that has no place in the list has nothing to press.
    pub(super) fn say(&self, row: &Row, place: Option<IndexPath>) -> Beside<'_> {
        let now = Instant::now();
        let today = mailbox_today(&self.time_zone);
        let dismiss = self.on_dismiss.clone();
        Beside {
            faces: self.faces.as_ref(),
            excerpt: self.body_excerpt.as_ref(),
            account: self.account_names.get(&row.account).cloned(),
            received: short_date(row.received_at, &self.time_zone, today),
            due: self.due(row).map(|due| Due {
                words: due_label(due, today),
                brief: due_brief(due, today),
                near: countdown::day(due).map(|day| Nearness::of(day, today)),
            }),
            dismiss: dismiss
                .filter(|_| place.is_some_and(|place| place.section < self.mailbox_section())),
            index: place.map_or(0, |place| place.row),
            dot: self.dot(row, now),
        }
    }

    /// The heading over a section, where it does not stand beside it.
    pub(super) fn over(&self, section: usize, cx: &App) -> Option<impl IntoElement + use<>> {
        let title = self.heading(section)?;
        let attention = section < self.mailbox_section();
        let show_all = self
            .on_show_all
            .clone()
            .filter(|_| attention && self.priority.more);
        Some(
            div()
                .id(("mailbox-section", section))
                .h(self.shape.heading())
                .flex()
                .items_center()
                .gap_1p5()
                .px_4()
                .pt_1()
                .when(attention, |view| {
                    view.child(
                        Icon::new(AssetIcon::AlarmClock)
                            .xsmall()
                            .text_color(cx.theme().warning),
                    )
                })
                .child(
                    Label::new(title)
                        .flex_1()
                        .text_xs()
                        .font_semibold()
                        .when(!attention, |title| {
                            title.text_color(cx.theme().muted_foreground)
                        }),
                )
                .children(show_all.map(show_all_button)),
        )
    }
}

impl ListDelegate for Rows {
    type Item = ListItem;

    fn sections_count(&self, _: &App) -> usize {
        self.sections()
    }

    fn items_count(&self, section: usize, _: &App) -> usize {
        self.section(section).len()
    }

    fn item_key(&self, index: IndexPath, _: &App) -> Option<SelectionKey> {
        self.row(index).map(Row::key)
    }

    fn render_section_header(
        &mut self,
        section: usize,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<impl IntoElement> {
        (self.shape != Shape::Wide)
            .then(|| self.over(section, cx))
            .flatten()
    }

    fn render_item(
        &mut self,
        index: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        #[cfg(test)]
        crate::counts::add(crate::counts::Count::Row);
        let row = self.row(index)?;
        let priority = index.section < self.mailbox_section();
        let action = self.on_row_action.clone();
        let chosen = self.selected.is_some_and(|selected| selected.eq_row(index));
        let target = row.clone();
        let open = self.on_open.clone().map(|open| (open, row.clone()));
        let words = self.say(row, Some(index));
        let due = words.due.as_ref().map(|due| due.words.as_str());
        let label = row.accessibility_label(&words.received, priority, due);
        let indent = self.indent();
        let wide = indent > px(0.);
        // A heading beside its rows is in the line of the first of them.
        let first = wide && index.row == 0;
        // What is drawn above the list need not be drawn in it, but its buttons can be pressed.
        let drawn = !self.staged || priority;
        let beside = (wide && drawn).then(|| {
            let heading = self.heading(index.section).filter(|_| first);
            let show_all = self
                .on_show_all
                .clone()
                .filter(|_| priority && self.priority.more && index.row == 1);
            margin(heading, priority, cx)
                .absolute()
                .left(px(4.) - indent)
                .children(show_all.map(show_all_button))
        });
        let content = drawn.then(|| words.arrange(row, self.shape, cx));
        let content = div()
            .id(("message-row-menu", row.id.cast_unsigned()))
            .group(HOVERED)
            // Kit's item is as high as what is in it, and the whole row is one button.
            .h(self.shape.row() - px(2.))
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .pl_1()
            .pr_3()
            .when_some(open, |view, (open, row)| {
                view.on_click(move |click, window, cx| {
                    let keys = click.modifiers();
                    if click.click_count() == 1 && !keys.shift && !keys.secondary(cx) {
                        open(&row, window, cx);
                    }
                })
            })
            .relative()
            .when(first && index.section > 0, |view| {
                view.child(line(cx).left(px(12.) - indent))
            })
            .children(beside)
            .children(content)
            // Kit marks the row that a menu is for, but the menu keeps the click from the list.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |list, _, window, cx| {
                    list.set_right_clicked_index(Some(index), window, cx);
                    cx.notify();
                }),
            )
            .context_menu(move |menu, _, _| match &action {
                Some(action) => row_menu(menu, &target, action),
                None => menu,
            });
        Some(
            // A list item is exposed as a named row only with an explicit role. Kit's item
            // supplies the id and the label; without the role, assistive technology sees an
            // unnamed element and keyboard focus has no name.
            ListItem::new(index)
                .role(Role::ListItem)
                .when(chosen, ListItem::aria_active_descendant)
                .h(self.shape.row())
                .px_0()
                .py_0()
                // What is chosen does not cover the heading.
                .ml(SIDE + indent)
                .mr(SIDE)
                .rounded(cx.theme().radius)
                // Keeps chosen rows apart.
                .border_y_1()
                .border_color(crate::look::gap(cx))
                // Its round corners would cut the line of a section, which parts the rows too.
                .when(first && index.section > 0, |item| {
                    item.border_t_0().pt(px(1.))
                })
                .accessibility_label(label)
                .when(chosen, |item| item.child(glint(cx)))
                .child(content),
        )
    }

    fn set_selected_index(
        &mut self,
        selected: Option<IndexPath>,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        // ListState owns the index and focus. Only ListEvent::Confirm opens mail.
        self.choose(selected, cx.reduce_motion());
        cx.notify();
    }

    fn has_more(&self, _: &App) -> bool {
        self.more && !self.loading
    }

    fn load_more(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        if self.more
            && !self.loading
            && let Some(load) = self.on_load_more.clone()
        {
            self.more = false;
            window.defer(cx, move |window, cx| load(window, cx));
        }
    }

    fn loading(&self, _: &App) -> bool {
        self.loading && self.items.is_empty()
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        let relating = self.searching && self.relating;
        let incomplete = self.searching && self.indexing_words;
        let scene = if self.searching {
            Scene::Search
        } else if self.has_accounts && !self.fetching {
            Scene::Clear
        } else {
            Scene::Launch
        };
        Empty::new().header(
            EmptyHeader::new()
                .media(EmptyMedia::new().child(scene))
                .title(EmptyTitle::new().child(if relating || incomplete {
                    "Still searching".to_owned()
                } else if self.searching {
                    format!("No matches in {}", self.place)
                } else if self.fetching && self.has_accounts {
                    "Getting your mail…".to_owned()
                } else {
                    "No mail here".to_owned()
                }))
                .description(EmptyDescription::new().child(if relating {
                    "No mail with these words. Looking for related mail…"
                } else if incomplete {
                    "More results may appear while your mail is being indexed."
                } else if self.searching {
                    "Try other words. Mail that has not been downloaded yet is not searched."
                } else if self.has_accounts {
                    if self.fetching {
                        "The newest messages arrive first."
                    } else {
                        "New messages will appear here."
                    }
                } else {
                    "Open Settings to add an account."
                })),
        )
    }
}
