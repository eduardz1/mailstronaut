//! How the list draws its rows and headings.

use std::time::Instant;

use gpui::assets::IconName as AssetIcon;
use gpui::base::{Selectable, SelectionKey, StyledExt};
use gpui::component::{
    ActiveTheme as _, Icon, IndexPath, Sizable as _,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle},
    label::Label,
    list::{ListDelegate, ListItem, ListState},
    skeleton::Skeleton,
};
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, Role, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};

use super::{
    Row, Rows, Shape,
    cells::{Due, HOVERED},
    dates::{due_brief, due_label, mailbox_today, short_date},
    shape::{Beside, margin},
    stage::{EDGE, SIDE, glint, line, ring},
};
use crate::{
    countdown::{self, Nearness},
    scene::{Scene, Waiting},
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

    /// What is over a section: its heading, or a line where that stands beside the rows.
    pub(super) fn over(&self, section: usize, cx: &App) -> Option<AnyElement> {
        let title = self.heading(section)?;
        if self.shape == Shape::Wide {
            let parted = (section > 0).then(|| line(cx));
            let room = div().relative().h(self.shape.heading()).children(parted);
            return Some(room.into_any_element());
        }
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
                .pl(SIDE + EDGE)
                .pr_4()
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
                .children(show_all.map(show_all_button))
                .into_any_element(),
        )
    }
}

/// A row in Kit's list, which knows the rows that are chosen but not the one that is open.
///
/// The arrow keys only go past mail, so where they are looks like what the pointer is on. While
/// another message is open it also has a ring, as Delete is for this row and not for that one.
#[derive(IntoElement)]
pub struct Line {
    item: ListItem,
    content: AnyElement,
    open: bool,
    several: bool,
    keys: Keys,
}

/// Where the arrow keys are, seen from a row.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Keys {
    Elsewhere,
    Here,
    /// Here, while another message is open.
    Apart,
}

impl Selectable for Line {
    fn selected(mut self, selected: bool) -> Self {
        self.item = self.item.selected(selected);
        self
    }

    fn is_selected(&self) -> bool {
        self.item.is_selected()
    }

    fn secondary_selected(mut self, selected: bool) -> Self {
        self.item = self.item.secondary_selected(selected);
        self
    }
}

impl RenderOnce for Line {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let chosen = if self.several {
            self.item.is_selected()
        } else {
            self.open
        };
        self.item
            .selected(chosen)
            .when(chosen && self.open, |item| item.child(glint(cx)))
            .when(!chosen && self.keys != Keys::Elsewhere, |item| {
                item.bg(cx.theme().list_hover)
                    .when(self.keys == Keys::Apart, |item| item.child(ring(cx)))
            })
            .child(self.content)
    }
}

impl ListDelegate for Rows {
    type Item = Line;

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
        self.over(section, cx)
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
        let chosen = self.selected.is_some_and(|selected| selected.eq_row(index));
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
            .pl(EDGE)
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
            .children(beside)
            .children(content);
        let item =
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
                .accessibility_label(label);
        Some(Line {
            item,
            content: content.into_any_element(),
            open: self.is_open(row),
            several: self.several,
            keys: match (chosen && self.focused, &self.open) {
                (false, _) => Keys::Elsewhere,
                (true, None) => Keys::Here,
                (true, Some(_)) => Keys::Apart,
            },
        })
    }

    fn set_selected_index(
        &mut self,
        selected: Option<IndexPath>,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) {
        // ListState owns the index and focus. Only ListEvent::Confirm opens mail.
        self.selected = selected;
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
        // What an empty place says stays until something else is known.
        self.loading && !self.seen && self.items.is_empty()
    }

    /// Most places are read within a frame or two, and grey lines for so short a time only flicker.
    fn render_loading(
        &mut self,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        let line = |width: f32| Skeleton::new().h_4().w(gpui::relative(width)).max_w_full();
        let lines = (0..3).map(|_| div().v_flex().gap_2().child(line(0.4)).child(line(0.7)));
        let late = Animation::new(crate::motion::LONG).with_easing(|time| time.powi(4));
        let lines = div().v_flex().p_4().gap_6().children(lines);
        lines.with_animation("reading", late, Styled::opacity)
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        let none = format!("No matches in {}", self.place);
        let still = Waiting(Scene::Search).into_any_element();
        let (scene, title, words) = if self.searching && self.relating {
            let words = "No mail with these words. Looking for related mail…";
            (still, "Still searching", words)
        } else if self.searching && self.indexing_words {
            let words = "More results may appear while your mail is being indexed.";
            (still, "Still searching", words)
        } else if self.searching {
            let words = "Try other words. Mail that has not been downloaded yet is not searched.";
            (Scene::Search.into_any_element(), none.as_str(), words)
        } else if self.fetching {
            let words = "The newest messages arrive first.";
            let scene = Waiting(Scene::Launch).into_any_element();
            (scene, "Getting your mail…", words)
        } else if self.only_unread {
            let words = "All mail here has been read.";
            (Scene::Clear.into_any_element(), "No unread mail", words)
        } else if self.missing {
            let words = "Check for mail to fetch it.";
            (
                Scene::Launch.into_any_element(),
                "Not downloaded yet",
                words,
            )
        } else if self.has_accounts {
            let words = "New messages will appear here.";
            (Scene::Clear.into_any_element(), "No mail here", words)
        } else {
            let words = "Open Settings to add an account.";
            (Scene::Launch.into_any_element(), "No mail here", words)
        };
        Empty::new().header(
            EmptyHeader::new()
                .media(EmptyMedia::new().child(scene))
                .title(EmptyTitle::new().child(Label::new(title.to_owned())))
                .description(EmptyDescription::new().child(Label::new(words))),
        )
    }
}
