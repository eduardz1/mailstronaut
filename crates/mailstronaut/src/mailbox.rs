//! The list of conversations. Selecting one does not mark it as read.

pub mod cells;
pub mod dates;

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
};

use gpui::base::{SelectionKey, StyledExt};
use gpui::component::{
    ActiveTheme as _, IndexPath, Sizable as _,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
    label::Label,
    list::{ListDelegate, ListItem, ListState},
    menu::ContextMenuExt as _,
};
use gpui::{
    App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Role,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use mailstronaut_core::store::{analysis::PriorityItem, mailbox::FolderRole};
use mailstronaut_mail::imap::FlagChange;
use mailstronaut_search::excerpt::BodyExcerpt;

use crate::faces::{self, Faces};

use cells::{row_menu, row_preview, row_sender, row_subject, unread_mark};
use dates::{date_heading, due_label, mailbox_today, short_date};

const ROW_HEIGHT: Pixels = px(78.);

const SECTION_HEIGHT: Pixels = px(32.);

#[derive(Clone)]
pub struct Row {
    pub account: String,
    pub id: i64,
    pub conversation: Option<i64>,
    pub sender: String,
    /// Whose picture stands beside the row.
    pub address: Option<String>,
    /// Whom the mail is for, in a folder of mail the reader wrote.
    pub recipients: Option<String>,
    pub subject: String,
    pub preview: String,
    pub unread: u32,
    pub messages: u32,
    pub received_at: i64,
    /// This original's own flags, separate from the group's unread count.
    pub seen: bool,
    pub starred: bool,
    pub files: bool,
    /// When it leaves the priority group, if it is in it.
    pub expires_at: Option<i64>,
}

impl From<mailstronaut_core::store::conversations::Summary> for Row {
    fn from(row: mailstronaut_core::store::conversations::Summary) -> Self {
        Self {
            unread: row.unread,
            conversation: row.conversation,
            messages: row.cached_messages,
            account: row.latest.account,
            id: row.latest.id,
            sender: row.latest.sender,
            address: row.latest.address,
            recipients: row.recipients,
            subject: row.latest.subject,
            preview: row.latest.preview,
            received_at: row.latest.received_at,
            seen: row.latest.seen,
            starred: row.latest.starred,
            files: row.files,
            expires_at: None,
        }
    }
}

impl Row {
    /// The other side of the correspondence.
    fn people(&self) -> String {
        self.recipients
            .as_ref()
            .map_or_else(|| self.sender.clone(), |people| format!("To {people}"))
    }

    /// The name on the picture beside the row.
    fn face(&self) -> &str {
        self.recipients.as_deref().unwrap_or(&self.sender)
    }

    fn accessibility_label(&self, received: &str, priority: bool, due: Option<&str>) -> String {
        let count = if self.messages == 1 {
            if self.unread == 0 { "read" } else { "unread" }.to_owned()
        } else {
            format!("{} messages, {} unread", self.messages, self.unread)
        };
        let people = self.people();
        let mut fields = vec![
            people.as_str(),
            self.subject.as_str(),
            self.account.as_str(),
            received,
            &count,
        ];
        if priority {
            fields.push("Needs attention");
        }
        if self.starred {
            fields.push("starred");
        }
        if self.files {
            fields.push("has files");
        }
        fields.extend(due);
        if !self.preview.is_empty() {
            fields.push(&self.preview);
        }
        fields.join(" · ")
    }

    fn resolve_merge(mut self, aliases: &HashMap<i64, i64>) -> Self {
        if let Some(&survivor) = self.conversation.and_then(|id| aliases.get(&id)) {
            self.conversation = Some(survivor);
        }
        self
    }

    /// Conversations and messages without one are numbered separately.
    fn key(&self) -> SelectionKey {
        self.conversation
            .map_or(self.id << 1, |id| id << 1 | 1)
            .cast_unsigned()
            .into()
    }

    pub fn same_group(&self, other: &Self) -> bool {
        self.account == other.account
            && match (self.conversation, other.conversation) {
                (Some(a), Some(b)) => a == b,
                _ => self.id == other.id,
            }
    }
}

/// A name for an avatar, which makes initials of its words: "Lamp & Lens" is LL, not L&.
pub fn face(name: &str) -> String {
    name.split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Internal metadata cursor; batches never become user-facing pages.
#[derive(Default)]
pub struct Browse {
    pub after: Option<mailstronaut_core::store::mailbox::Cursor>,
    pub loaded: usize,
    pub more: bool,
    pub pending: bool,
}

pub fn addresses(addresses: &[mailstronaut_core::mime::Mailbox]) -> String {
    if addresses.is_empty() {
        return "—".into();
    }
    addresses
        .iter()
        .map(|mailbox| match (&mailbox.name, &mailbox.address) {
            (Some(name), Some(address)) => format!("{name} <{address}>"),
            (Some(name), None) => name.clone(),
            (None, Some(address)) => address.clone(),
            (None, None) => "—".into(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub type Dismiss = Rc<dyn Fn(i64, &mut Window, &mut App)>;

pub type RowMenuAction = Rc<dyn Fn(&Row, RowAction, &mut Window, &mut App)>;

#[derive(Clone, Copy)]
pub enum RowAction {
    Open,
    Flag(FlagChange, bool),
    Move(FolderRole),
}

pub type Open = Rc<dyn Fn(&Row, &mut Window, &mut App)>;

/// Called when the user asks to see every conversation that needs attention.
pub type ShowAll = Rc<dyn Fn(&mut Window, &mut App)>;

/// The priority group as it is shown, and whether more conversations need attention.
#[derive(Default)]
pub struct Priority {
    pub rows: Vec<Row>,
    /// Everything that needs attention, listed at the top or not: deadlines are shown
    /// wherever their mail is.
    pub items: Vec<PriorityItem>,
    pub more: bool,
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent Kit loading, search, expansion and continuation flags are not mutually exclusive states"
)]
pub struct Rows {
    pub items: Vec<Row>,
    /// Pictures of the people in them.
    pub faces: Option<Faces>,
    /// Headings over runs of `items`, unless those are matches of a search.
    pub dates: Vec<(String, Range<usize>)>,
    /// The priority group, shown above the mailbox only when it has something in it.
    pub priority: Priority,
    /// Mail that is about the search without containing its words, below what does.
    pub related: Vec<Row>,
    /// Related mail for a new search has not been looked up yet.
    pub relating: bool,
    /// Whether the user asked for every conversation that needs attention.
    pub show_all_priority: bool,
    pub loading: bool,
    pub searching: bool,
    pub indexing_words: bool,
    /// Mail is being fetched, so an empty list is probably only empty for now.
    pub fetching: bool,
    pub has_accounts: bool,
    /// Account labels by ID, while mail of several accounts is listed together.
    pub account_names: HashMap<String, String>,
    pub time_zone: String,
    /// Called with a row's message when the user dismisses it from the priority group.
    pub on_dismiss: Option<Dismiss>,
    pub on_row_action: Option<RowMenuAction>,
    /// A plain click. With Ctrl or Shift, Kit only changes what is selected.
    pub on_open: Option<Open>,
    /// Called when the user asks for every conversation that needs attention.
    pub on_show_all: Option<ShowAll>,
    /// Kit calls this near the end of the virtualized list.
    pub on_load_more: Option<ShowAll>,
    pub more: bool,
    /// The current unqualified word query, used for exact offsets in visible previews.
    pub body_excerpt: Option<BodyExcerpt>,
    /// The row that keyboard selection is on. Kit keeps focus on the list, so assistive
    /// technology is told about this row through the active-descendant relationship.
    pub selected: Option<IndexPath>,
}

impl Rows {
    fn waiting<'a>(&'a self, row: &Row) -> impl Iterator<Item = &'a PriorityItem> + use<'a> {
        let (id, conversation) = (row.id, row.conversation);
        self.priority.items.iter().filter(move |item| {
            item.id == id || item.conversation.is_some() && item.conversation == conversation
        })
    }

    /// The nearest deadline in this row's conversation.
    pub fn due<'a>(&'a self, row: &Row) -> Option<&'a str> {
        self.waiting(row).find_map(|item| item.due.as_deref())
    }

    /// What to read once `left` have left the list: the next conversation, else the previous.
    pub fn neighbour(&self, left: &[Row]) -> Option<IndexPath> {
        let places = || {
            (0..self.sections()).flat_map(|section| {
                (0..self.section(section).len())
                    .map(move |row| IndexPath::new(row).section(section))
            })
        };
        let gone = |place: &IndexPath| {
            self.row(*place)
                .is_some_and(|row| left.iter().any(|gone| gone.same_group(row)))
        };
        let here = places().position(|place| gone(&place))?;
        places()
            .skip(here)
            .find(|place| !gone(place))
            .or_else(|| places().take(here).filter(|place| !gone(place)).last())
    }

    pub fn current(&self, target: &Row) -> Option<&Row> {
        self.items
            .iter()
            .chain(&self.priority.rows)
            .chain(&self.related)
            .find(|row| row.account == target.account && row.id == target.id)
    }

    /// Append metadata without duplicating conversations or ungrouped originals.
    pub fn append(&mut self, rows: Vec<Row>) {
        let existing = self.items.iter().chain(&self.priority.rows);
        let mut groups = HashSet::new();
        let mut ungrouped = HashSet::new();
        let mut messages = HashSet::new();
        for row in existing {
            messages.insert((row.account.clone(), row.id));
            if let Some(group) = row.conversation {
                groups.insert((row.account.clone(), group));
            } else {
                ungrouped.insert((row.account.clone(), row.id));
            }
        }
        for row in rows {
            let message = (row.account.clone(), row.id);
            let duplicate = row.conversation.map_or_else(
                || messages.contains(&message),
                |group| {
                    groups.contains(&(row.account.clone(), group)) || ungrouped.contains(&message)
                },
            );
            if duplicate {
                continue;
            }
            messages.insert(message.clone());
            if let Some(group) = row.conversation {
                groups.insert((row.account.clone(), group));
            } else {
                ungrouped.insert(message);
            }
            self.items.push(row);
        }
        self.set_dates();
    }

    /// Mail is listed by date, so equal headings are next to each other.
    fn set_dates(&mut self) {
        self.dates.clear();
        if self.searching {
            return;
        }
        let today = mailbox_today(&self.time_zone);
        for (index, row) in self.items.iter().enumerate() {
            let heading = date_heading(row.received_at, &self.time_zone, today);
            match self.dates.last_mut() {
                Some((last, rows)) if *last == heading => rows.end = index + 1,
                _ => self.dates.push((heading, index..index + 1)),
            }
        }
    }

    /// Reading ends a message's priority, but moving its row away the moment it opens would
    /// put another message under the pointer. The open one stays until another is opened.
    pub fn keep_open(&self, open: &Row, group: &mut Priority, rows: &[Row]) {
        if group.rows.iter().any(|row| row.same_group(open)) {
            return;
        }
        let Some((index, old)) = self
            .priority
            .rows
            .iter()
            .enumerate()
            .find(|(_, row)| row.same_group(open))
        else {
            return;
        };
        let now = chrono::Utc::now().timestamp();
        if old.expires_at.is_some_and(|expires| expires <= now) {
            return;
        }
        if let Some(row) = rows.iter().find(|row| row.same_group(open)) {
            let mut row = row.clone();
            row.expires_at = old.expires_at;
            group.rows.insert(index.min(group.rows.len()), row);
        }
    }

    /// Show mail related to the search, except what is already listed.
    pub fn relate(&mut self, mut rows: Vec<Row>) {
        rows.retain(|row| !self.items.iter().any(|other| other.same_group(row)));
        self.related = rows;
    }

    /// Related mail waits until every message with the words is listed, so it never moves.
    const fn shows_related(&self) -> bool {
        !self.related.is_empty() && !self.more
    }

    fn positions(&self) -> impl Iterator<Item = (&Row, Pixels)> {
        let header = if self.has_headings() {
            SECTION_HEIGHT
        } else {
            px(0.)
        };
        let mut y = px(0.);
        (0..self.sections()).flat_map(move |section| {
            let first = y + header;
            let rows = self.section(section);
            y = first + ROW_HEIGHT * rows.len();
            rows.iter()
                .enumerate()
                .map(move |(row, item)| (item, first + ROW_HEIGHT * row))
        })
    }

    fn anchor(&self, offset: Pixels) -> Option<(Row, Pixels)> {
        if offset >= px(0.) {
            return None;
        }
        self.positions()
            .find(|(_, y)| *y + ROW_HEIGHT > -offset)
            .map(|(row, y)| (row.clone(), -offset - y))
    }

    fn anchored_offset(
        &self,
        anchor: (Row, Pixels),
        aliases: &HashMap<i64, i64>,
    ) -> Option<Pixels> {
        let row = anchor.0.resolve_merge(aliases);
        self.positions()
            .find(|(candidate, _)| candidate.same_group(&row))
            .map(|(_, y)| -y - anchor.1)
    }

    /// The mailbox comes second whenever the priority group is shown.
    const fn mailbox_section(&self) -> usize {
        if self.priority.rows.is_empty() { 0 } else { 1 }
    }

    /// Where related mail is, or would be.
    fn related_section(&self) -> usize {
        self.mailbox_section() + self.dates.len().max(1)
    }

    fn sections(&self) -> usize {
        self.related_section() + usize::from(self.shows_related())
    }

    /// The list gives every section the first one's header height, so either all of them have
    /// a heading or none does.
    const fn has_headings(&self) -> bool {
        !self.priority.rows.is_empty() || !self.dates.is_empty() || self.shows_related()
    }

    pub fn row(&self, index: IndexPath) -> Option<&Row> {
        self.section(index.section).get(index.row)
    }

    fn section(&self, section: usize) -> &[Row] {
        if section >= self.related_section() {
            return &self.related;
        }
        let Some(group) = section.checked_sub(self.mailbox_section()) else {
            return &self.priority.rows;
        };
        self.dates
            .get(group)
            .map_or(&self.items[..], |(_, rows)| &self.items[rows.clone()])
    }

    /// Where a conversation is listed.
    pub fn place(&self, row: &Row) -> Option<IndexPath> {
        self.position(row.clone(), &HashMap::new())
    }

    fn position(&self, row: Row, aliases: &HashMap<i64, i64>) -> Option<IndexPath> {
        let row = row.resolve_merge(aliases);
        (0..self.sections()).find_map(|section| {
            let mut rows = self.section(section).iter();
            let found = rows.position(|other| other.same_group(&row))?;
            Some(IndexPath::new(found).section(section))
        })
    }
}

/// Cuts a priority group to `limit` rows unless `show_all` asks for all of it, and says
/// whether anything was cut. The store is asked for one row past the limit to tell that.
pub fn cut_group<T>(items: &mut Vec<T>, limit: usize, show_all: bool) -> bool {
    let more = !show_all && items.len() > limit;
    if more {
        items.truncate(limit);
    }
    more
}

/// Keep passive selection by group, without scrolling or confirming it.
pub fn replace(
    list: &mut ListState<Rows>,
    rows: Vec<Row>,
    window: &mut Window,
    cx: &mut Context<ListState<Rows>>,
) {
    replace_with_priority(list, rows, Priority::default(), &HashMap::new(), window, cx);
}

/// Like [`replace`], with a priority group. A conversation in the group is not repeated
/// in the mailbox below it.
pub fn replace_with_priority(
    list: &mut ListState<Rows>,
    mut rows: Vec<Row>,
    priority: Priority,
    aliases: &HashMap<i64, i64>,
    window: &mut Window,
    cx: &mut Context<ListState<Rows>>,
) {
    let anchor = list.delegate().anchor(list.scroll_handle().offset().y);
    // The next Shift range starts at the first of these and the keyboard moves from the last.
    let lead = list.selected_index();
    let mut old = list.selected_indices(cx);
    if old.first() == lead.as_ref() {
        old.reverse();
    } else {
        old.sort_by_key(|place| Some(place) == lead.as_ref());
    }
    let old: Vec<_> = old
        .into_iter()
        .filter_map(|place| list.delegate().row(place).cloned())
        .collect();
    rows.retain(|row| !priority.rows.iter().any(|other| other.same_group(row)));
    let related = std::mem::take(&mut list.delegate_mut().related);
    list.delegate_mut().items = rows;
    list.delegate_mut().set_dates();
    list.delegate_mut().relate(related);
    list.delegate_mut().priority = priority;
    list.delegate_mut().loading = false;
    list.delegate_mut().more = false;
    let selected: Vec<_> = old
        .into_iter()
        .filter_map(|old| list.delegate().position(old, aliases))
        .collect();
    list.set_selected_indices(selected, window, cx);
    if let Some(y) = anchor.and_then(|anchor| list.delegate().anchored_offset(anchor, aliases)) {
        let mut offset = list.scroll_handle().offset();
        offset.y = y;
        list.scroll_handle().set_offset(offset);
    }
    cx.notify();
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
        if !self.has_headings() {
            return None;
        }
        let mut show_all = None;
        let title = if section >= self.related_section() {
            "Related".into()
        } else if let Some(group) = section.checked_sub(self.mailbox_section()) {
            self.dates
                .get(group)
                .map_or_else(|| "Matches".into(), |(heading, _)| heading.clone())
        } else {
            show_all = self.on_show_all.clone().filter(|_| self.priority.more);
            "Needs attention".to_owned()
        };
        Some(
            div()
                .id(("mailbox-section", section))
                .h(SECTION_HEIGHT)
                .flex()
                .items_center()
                .justify_between()
                .px_4()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(
                    Label::new(title)
                        .text_xs()
                        .font_semibold()
                        .text_color(cx.theme().muted_foreground),
                )
                .when_some(show_all, |view, show_all| {
                    view.child(
                        Button::new("show-all-priority")
                            .ghost()
                            .xsmall()
                            .label("Show all")
                            .on_click(move |_, window, cx| show_all(window, cx)),
                    )
                }),
        )
    }

    fn render_item(
        &mut self,
        index: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<Self::Item> {
        let row = self.row(index)?;
        let today = mailbox_today(&self.time_zone);
        let due = self.due(row).map(|due| due_label(due, today));
        let priority = index.section < self.mailbox_section();
        let received = short_date(row.received_at, &self.time_zone, today);
        let account = self.account_names.get(&row.account).cloned();
        let dismiss = priority
            .then(|| self.on_dismiss.clone())
            .flatten()
            .map(|dismiss| (dismiss, row.id));
        let action = self.on_row_action.clone();
        let target = row.clone();
        let open = self.on_open.clone().map(|open| (open, row.clone()));
        Some(
            // A list item is exposed as a named row only with an explicit role. Kit's item
            // supplies the id and the label; without the role, assistive technology sees an
            // unnamed element and keyboard focus has no name.
            ListItem::new(index)
                .role(Role::ListItem)
                .when(
                    self.selected.is_some_and(|selected| selected.eq_row(index)),
                    ListItem::aria_active_descendant,
                )
                .h(ROW_HEIGHT)
                .px_0()
                .py_0()
                .border_b_1()
                .border_color(cx.theme().border)
                .accessibility_label(row.accessibility_label(&received, priority, due.as_deref()))
                .child(
                    div()
                        .id(("message-row-menu", row.id.cast_unsigned()))
                        .size_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .pl_2()
                        .pr_4()
                        .py_2()
                        .when_some(open, |view, (open, row)| {
                            view.on_click(move |click, window, cx| {
                                let keys = click.modifiers();
                                if click.click_count() == 1 && !keys.shift && !keys.secondary(cx) {
                                    open(&row, window, cx);
                                }
                            })
                        })
                        .child(unread_mark(row.unread > 0, cx))
                        .child(
                            faces::avatar(self.faces.as_ref(), row.face(), row.address.as_deref())
                                .with_size(px(32.)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(row_sender(row, account, received, cx))
                                .child(row_subject(row, dismiss, index.row, cx))
                                .child(row_preview(row, self.body_excerpt.as_ref(), due, cx)),
                        )
                        .context_menu(move |menu, _, _| match &action {
                            Some(action) => row_menu(menu, &target, action),
                            None => menu,
                        }),
                ),
        )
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
        self.loading && self.items.is_empty()
    }

    fn render_empty(
        &mut self,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        let relating = self.searching && self.relating;
        let incomplete = self.searching && self.indexing_words;
        Empty::new().header(
            EmptyHeader::new()
                .title(EmptyTitle::new().child(if relating || incomplete {
                    "Still searching"
                } else if self.searching {
                    "No matches"
                } else if self.fetching && self.has_accounts {
                    "Getting your mail…"
                } else {
                    "No mail here"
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

#[cfg(test)]
mod tests;
