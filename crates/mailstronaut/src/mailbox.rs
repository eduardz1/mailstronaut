//! Standard GPUI Kit list; selection never authorizes reading a message.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
};

use gpui::base::{SelectionKey, StyledExt};
use gpui::component::{
    ActiveTheme as _, Icon, IconName, IndexPath, Sizable as _,
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyDescription, EmptyHeader, EmptyTitle},
    label::Label,
    list::{ListDelegate, ListItem, ListState},
    menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
    tag::Tag,
};
use gpui::{
    App, Context, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Role, StatefulInteractiveElement as _, Styled as _, StyledText, Window, div,
    prelude::FluentBuilder as _, px,
};
use mailstronaut_core::store::{analysis::PriorityItem, mailbox::FolderRole};
use mailstronaut_mail::imap::FlagChange;
use mailstronaut_search::excerpt::BodyExcerpt;

use crate::faces::{self, Faces};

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

/// The declared timezone, else the system's, else UTC. Civil-time features such as
/// "tomorrow morning" need a real zone even when the configuration leaves it out.
pub fn local_zone(declared: Option<&str>) -> String {
    declared
        .map(str::to_owned)
        .or_else(|| iana_time_zone::get_timezone().ok())
        .filter(|zone| zone.parse::<chrono_tz::Tz>().is_ok())
        .unwrap_or_else(|| "UTC".into())
}

fn civil(timestamp: i64, zone: &str) -> Option<chrono::DateTime<chrono_tz::Tz>> {
    let zone = zone.parse::<chrono_tz::Tz>().unwrap_or(chrono_tz::UTC);
    Some(chrono::DateTime::from_timestamp(timestamp, 0)?.with_timezone(&zone))
}

/// As little of a date as tells it apart from the others in a list.
pub fn short_date(timestamp: i64, zone: &str, today: chrono::NaiveDate) -> String {
    use chrono::Datelike as _;
    let Some(date) = civil(timestamp, zone) else {
        return String::new();
    };
    let format = match (today - date.date_naive()).num_days() {
        0 => "%H:%M",
        1 => "Yesterday",
        2..=6 => "%A",
        _ if date.year() == today.year() => "%-d %b",
        _ => "%-d %b %Y",
    };
    date.format(format).to_string()
}

/// The heading a row belongs under: the further back, the coarser.
fn date_heading(timestamp: i64, zone: &str, today: chrono::NaiveDate) -> String {
    use chrono::Datelike as _;
    let Some(date) = civil(timestamp, zone).map(|date| date.date_naive()) else {
        return "Undated".into();
    };
    let week = |date: chrono::NaiveDate| date.week(chrono::Weekday::Mon).first_day();
    let format = match (today - date).num_days() {
        ..=0 => "Today",
        1 => "Yesterday",
        _ if week(date) == week(today) => "This week",
        _ if week(date) == week(today) - chrono::Days::new(7) => "Last week",
        _ if date.year() != today.year() => "%B %Y",
        _ if date.month() == today.month() => "Earlier this month",
        _ => "%B",
    };
    date.format(format).to_string()
}

/// A date and time without the zone, for the top of an open message.
pub fn long_date(timestamp: i64, zone: &str) -> String {
    civil(timestamp, zone).map_or_else(String::new, |date| {
        date.format("%a %-d %b %Y, %H:%M").to_string()
    })
}

/// Native display follows the declared timezone; date formatting stays in Chrono.
pub fn date(timestamp: i64, zone: &str) -> String {
    civil(timestamp, zone).map_or_else(
        || "Date unavailable".into(),
        |date| date.format("%-d %b %Y, %H:%M %Z").to_string(),
    )
}

/// Kit's text input draws a stray carriage return as a missing glyph, and MIME text
/// is normally CRLF. This changes only the displayed copy, never the cached original.
pub fn display_text(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// The day of a deadline as a person says it, relative to today in the same zone. The year
/// is left out only while the day and month cannot be taken for another one.
pub fn due_day(date: chrono::NaiveDate, today: chrono::NaiveDate) -> String {
    match (date - today).num_days() {
        0 => "today".to_owned(),
        1 => "tomorrow".to_owned(),
        -1 => "yesterday".to_owned(),
        days if days.abs() > 180 => date.format("%-d %b %Y").to_string(),
        _ => date.format("%-d %b").to_string(),
    }
}

/// A stored deadline, which is an ISO local date with or without a time.
pub fn due_label(due: &str, today: chrono::NaiveDate) -> String {
    let (date, time) = due
        .split_once(['T', ' '])
        .map_or((due, None), |(date, time)| (date, Some(time)));
    let Ok(date) = date.parse::<chrono::NaiveDate>() else {
        return "Has a deadline".into();
    };
    let day = due_day(date, today);
    let due = if date < today { "Was due" } else { "Due" };
    time.map_or_else(
        || format!("{due} {day}"),
        |time| format!("{due} {day}, {time}"),
    )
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

fn row_menu(mut menu: PopupMenu, row: &Row, action: &RowMenuAction) -> PopupMenu {
    for (title, choice) in [
        ("Open", RowAction::Open),
        (
            if row.unread == 0 {
                "Mark unread"
            } else {
                "Mark read"
            },
            RowAction::Flag(FlagChange::Seen, row.unread > 0),
        ),
        (
            if row.starred { "Unstar" } else { "Star" },
            RowAction::Flag(FlagChange::Starred, !row.starred),
        ),
        ("Archive", RowAction::Move(FolderRole::Archive)),
        ("Trash", RowAction::Move(FolderRole::Trash)),
    ] {
        let row = row.clone();
        let action = action.clone();
        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, window, cx| {
            action(&row, choice, window, cx);
        }));
    }
    menu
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
    /// Append metadata without duplicating canonical conversations or ungrouped originals.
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

/// Keep passive selection by canonical group, without scrolling or confirming it.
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

/// A dot beside unread mail, in a column of its own so that every sender lines up.
fn unread_mark(unread: bool, cx: &App) -> impl IntoElement {
    div().flex_none().w_2().pt_3().when(unread, |view| {
        view.child(div().size_2().rounded_full().bg(cx.theme().blue))
    })
}

fn row_sender(row: &Row, account: Option<String>, received: String, cx: &App) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    let small = |text: String| Label::new(text).text_xs().text_color(muted).flex_none();
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            Label::new(row.people())
                .flex_1()
                .min_w_0()
                .text_sm()
                .truncate()
                .when(row.unread > 0, StyledExt::font_semibold),
        )
        .when_some(account, |view, account| view.child(small(account)))
        .child(small(received))
}

fn row_subject(
    row: &Row,
    dismiss: Option<(Dismiss, i64)>,
    index: usize,
    cx: &App,
) -> impl IntoElement {
    let subject = if row.subject.trim().is_empty() {
        "(no subject)".to_owned()
    } else {
        row.subject.clone()
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .h_6()
        .child(
            Label::new(subject)
                .flex_1()
                .min_w_0()
                .text_sm()
                .truncate()
                .when(row.unread > 0, StyledExt::font_medium),
        )
        .when(row.messages > 1, |view| {
            view.child(Tag::secondary().small().child(row.messages.to_string()))
        })
        .when(row.files, |view| {
            view.child(
                Icon::new(gpui::assets::IconName::Paperclip)
                    .xsmall()
                    .text_color(cx.theme().muted_foreground),
            )
        })
        .when(row.starred, |view| {
            view.child(
                Icon::new(IconName::StarFill)
                    .xsmall()
                    .text_color(cx.theme().warning),
            )
        })
        .when_some(dismiss, |view, (dismiss, id)| {
            view.child(
                Button::new(("dismiss-priority", index))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Close)
                    .accessibility_label(format!("Dismiss priority for {}", row.subject))
                    .tooltip("Does not need attention")
                    .on_click(move |_, window, cx| {
                        // The row underneath must not also open, since opening a
                        // message marks it read.
                        cx.stop_propagation();
                        dismiss(id, window, cx);
                    }),
            )
        })
}

fn row_preview(
    row: &Row,
    excerpt: Option<&BodyExcerpt>,
    due: Option<String>,
    cx: &App,
) -> impl IntoElement {
    let style = HighlightStyle {
        color: Some(cx.theme().blue),
        ..Default::default()
    };
    let matches = excerpt.map_or_else(Vec::new, |excerpt| excerpt.highlights(&row.preview));
    div()
        .flex()
        .items_center()
        .gap_2()
        .when_some(due, |view, due| {
            // Amber text is too faint on a light row; the border carries the color.
            view.child(
                Tag::warning()
                    .outline()
                    .small()
                    .flex_none()
                    .text_color(cx.theme().foreground)
                    .child(due),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .truncate()
                .child(
                    StyledText::new(row.preview.clone())
                        .with_highlights(matches.into_iter().map(|range| (range, style))),
                ),
        )
}

pub fn mailbox_today(zone: &str) -> chrono::NaiveDate {
    let zone = zone.parse::<chrono_tz::Tz>().unwrap_or(chrono_tz::UTC);
    chrono::Utc::now().with_timezone(&zone).date_naive()
}

#[cfg(test)]
mod tests {
    use super::{Priority, PriorityItem, Row, Rows, cut_group, date, display_text, due_label};
    use gpui::px;
    use std::collections::HashMap;

    fn row(account: &str, id: i64, conversation: Option<i64>) -> Row {
        Row {
            account: account.into(),
            id,
            conversation,
            sender: String::new(),
            address: None,
            recipients: None,
            subject: String::new(),
            preview: String::new(),
            unread: 1,
            messages: 1,
            received_at: id,
            seen: false,
            starred: false,
            files: false,
            expires_at: None,
        }
    }

    #[test]
    fn an_open_message_keeps_its_place_in_the_group_until_another_is_opened() {
        let mut shown = Rows::default();
        shown.priority.rows = vec![row("a", 1, None), row("a", 2, None), row("a", 3, None)];
        let mailbox = [1, 2, 3].map(|id| {
            let mut row = row("a", id, None);
            row.seen = id == 2;
            row
        });
        let group = || Priority {
            rows: vec![row("a", 1, None), row("a", 3, None)],
            ..Priority::default()
        };
        let ids = |group: &Priority| group.rows.iter().map(|row| row.id).collect::<Vec<_>>();
        let mut kept = group();
        shown.keep_open(&row("a", 2, None), &mut kept, &mailbox);
        assert_eq!(ids(&kept), [1, 2, 3]);
        assert!(kept.rows[1].seen, "it shows as read");
        let mut other = group();
        shown.keep_open(&row("a", 3, None), &mut other, &mailbox);
        assert_eq!(ids(&other), [1, 3]);
        shown.priority.rows[1].expires_at = Some(0);
        let mut expired = group();
        shown.keep_open(&row("a", 2, None), &mut expired, &mailbox);
        assert_eq!(
            ids(&expired),
            [1, 3],
            "an expired one leaves even while open"
        );
    }

    #[test]
    fn a_deadline_shows_on_every_row_of_its_conversation() {
        let rows = Rows {
            priority: Priority {
                items: vec![PriorityItem {
                    id: 1,
                    conversation: Some(10),
                    due: Some("2026-11-15".into()),
                    expires_at: 0,
                }],
                ..Priority::default()
            },
            ..Rows::default()
        };
        assert_eq!(rows.due(&row("a", 1, None)), Some("2026-11-15"));
        assert_eq!(rows.due(&row("a", 2, Some(10))), Some("2026-11-15"));
        assert_eq!(rows.due(&row("a", 2, None)), None);
    }

    #[test]
    fn what_follows_a_moved_message_is_the_next_one_else_the_one_before() {
        let mut rows = Rows {
            items: vec![row("a", 3, None), row("a", 4, None)],
            ..Rows::default()
        };
        rows.priority.rows = vec![row("a", 1, None), row("a", 2, None)];
        let next = |id| {
            rows.neighbour(&[row("a", id, None)])
                .and_then(|place| rows.row(place))
                .map(|row| row.id)
        };
        assert_eq!(next(1), Some(2));
        assert_eq!(next(2), Some(3), "across the end of the priority group");
        assert_eq!(next(4), Some(3), "the last one has only one before it");
        assert_eq!(next(9), None);
        let after = |ids: &[i64]| {
            let left: Vec<_> = ids.iter().map(|id| row("a", *id, None)).collect();
            rows.neighbour(&left)
                .and_then(|place| rows.row(place))
                .map(|row| row.id)
        };
        assert_eq!(after(&[1, 3]), Some(2), "the first gap left behind");
        assert_eq!(after(&[3, 4]), Some(2));
        assert_eq!(after(&[1, 2, 3, 4]), None);
    }

    #[test]
    fn related_mail_comes_last_and_never_repeats_what_is_listed() {
        let mut rows = Rows {
            items: vec![row("a", 1, Some(10)), row("a", 2, None)],
            more: true,
            ..Rows::default()
        };
        rows.relate(vec![row("a", 3, Some(10)), row("a", 4, None)]);
        assert_eq!(rows.related.len(), 1);
        assert!(!rows.shows_related(), "more matches are still to come");
        rows.more = false;
        assert!(rows.shows_related());
        let found = rows.position(row("a", 4, None), &HashMap::new());
        let expected = gpui::component::IndexPath::new(0).section(1);
        assert_eq!(found, Some(expected));
        assert_eq!(rows.row(expected).map(|row| row.id), Some(4));
    }

    #[test]
    fn appending_batches_preserves_prefix_and_scoped_canonical_identity() {
        let mut rows = Rows {
            items: vec![row("a", 1, Some(10)), row("a", 2, None)],
            ..Rows::default()
        };
        rows.priority.rows.push(row("a", 3, Some(20)));
        rows.append(vec![
            row("a", 4, Some(10)),
            row("a", 2, Some(30)),
            row("a", 5, Some(20)),
            row("a", 1, None),
            row("b", 1, Some(10)),
            row("a", 6, Some(40)),
            row("a", 7, Some(40)),
        ]);
        let ids = rows
            .items
            .iter()
            .map(|r| (r.account.as_str(), r.id))
            .collect::<Vec<_>>();
        assert_eq!(ids, [("a", 1), ("a", 2), ("b", 1), ("a", 6)]);
        assert_eq!(rows.priority.rows.len(), 1);
        assert!(rows.items.iter().all(|r| !r.seen));
    }

    #[test]
    fn list_dates_say_only_what_tells_them_apart() {
        let today = "2026-12-22".parse().expect("date");
        for (date, expected) in [
            ("2026-12-22T09:05:00Z", "10:05"),
            // Local midnight decides the day, not UTC.
            ("2026-12-21T23:30:00Z", "00:30"),
            ("2026-12-21T12:00:00Z", "Yesterday"),
            ("2026-12-17T12:00:00Z", "Thursday"),
            ("2026-12-15T12:00:00Z", "15 Dec"),
            ("2025-12-22T12:00:00Z", "22 Dec 2025"),
        ] {
            let timestamp = chrono::DateTime::parse_from_rfc3339(date).expect("time");
            assert_eq!(
                super::short_date(timestamp.timestamp(), "Europe/Paris", today),
                expected
            );
        }
    }

    #[test]
    fn rows_are_listed_under_how_long_ago_they_came_except_in_a_search() {
        let today: chrono::NaiveDate = "2026-12-23".parse().expect("a Wednesday");
        for (days, expected) in [
            (0, "Today"),
            (1, "Yesterday"),
            (2, "This week"),
            (3, "Last week"),
            (9, "Last week"),
            (10, "Earlier this month"),
            (23, "November"),
            (400, "November 2025"),
        ] {
            let noon = (today - chrono::Days::new(days))
                .and_hms_opt(12, 0, 0)
                .expect("noon");
            assert_eq!(
                super::date_heading(noon.and_utc().timestamp(), "Europe/Rome", today),
                expected
            );
        }
        let now = chrono::Utc::now().timestamp();
        let mut rows = Rows::default();
        let old = |id| Row {
            received_at: id,
            ..row("a", id, None)
        };
        let recent = Row {
            received_at: now,
            ..row("a", 1000, None)
        };
        rows.append(vec![recent, old(3), old(2)]);
        assert_eq!(rows.sections(), 2);
        assert_eq!(rows.section(1).len(), 2);
        let place = rows.position(old(2), &HashMap::new()).expect("place");
        assert_eq!((place.section, place.row), (1, 1));
        let offsets: Vec<_> = rows.positions().map(|(_, y)| y).collect();
        assert_eq!(offsets, [px(32.), px(142.), px(220.)]);
        rows.searching = true;
        rows.set_dates();
        assert!(!rows.has_headings() && rows.sections() == 1);
    }

    #[test]
    fn an_avatar_shows_initials_of_words() {
        assert_eq!(super::face("Lamp & Lens"), "Lamp Lens");
        assert_eq!(super::face("\"Ada Rossi\""), "Ada Rossi");
    }

    #[test]
    fn a_refresh_keeps_the_visible_original_and_intra_row_offset() {
        let mut rows = Rows {
            items: (1..=10).map(|id| row("a", id, None)).collect(),
            ..Rows::default()
        };
        let anchor = rows.anchor(-px(200.)).expect("third row");
        assert_eq!(anchor.0.id, 3);
        rows.items.insert(0, row("a", 11, None));
        assert_eq!(
            rows.anchored_offset(anchor.clone(), &HashMap::new()),
            Some(-px(278.))
        );
        // A priority section adds two fixed header heights, without opening anything.
        rows.priority.rows.push(row("b", 12, None));
        assert_eq!(
            rows.anchored_offset(anchor, &HashMap::new()),
            Some(-px(420.))
        );
        assert!(
            rows.anchor(px(0.)).is_none(),
            "at the top newer mail should be visible"
        );
    }

    #[test]
    fn merge_preserves_passive_selection_and_intra_row_offset_across_sections() {
        let mut rows = Rows {
            items: vec![row("a", 10, Some(1)), row("a", 20, Some(2))],
            ..Rows::default()
        };
        let anchor = rows
            .anchor(-px(140.))
            .expect("16 pixels into the losing group");
        let selected = rows.items[1].clone();
        rows.items.clear();
        // A new original now represents the merged group in the priority section.
        rows.priority.rows = vec![row("b", 90, Some(9)), row("a", 30, Some(1))];
        let aliases = HashMap::from([(2, 1)]);
        assert_eq!(
            rows.position(selected.clone(), &aliases),
            Some(gpui::component::IndexPath::new(1))
        );
        assert_eq!(
            rows.anchored_offset(anchor.clone(), &aliases),
            Some(-px(172.))
        );
        assert!(rows.priority.rows.iter().all(|row| !row.seen));
        rows.priority.rows[1].account = "b".into();
        assert!(rows.position(selected, &aliases).is_none());
        assert!(rows.anchored_offset(anchor, &aliases).is_none());
    }

    #[test]
    fn a_full_priority_group_shows_its_limit_and_says_more_remain() {
        let mut items: Vec<u32> = (0..21).collect();
        assert!(cut_group(&mut items, 20, false));
        assert_eq!(items.len(), 20);
        assert_eq!(items.last(), Some(&19));
    }

    #[test]
    fn a_group_of_exactly_the_limit_has_nothing_more() {
        let mut items: Vec<u32> = (0..20).collect();
        assert!(!cut_group(&mut items, 20, false));
        assert_eq!(items.len(), 20);
    }

    #[test]
    fn show_all_keeps_every_row_and_cuts_nothing() {
        let mut items: Vec<u32> = (0..45).collect();
        assert!(!cut_group(&mut items, 20, true));
        assert_eq!(items.len(), 45);
    }

    #[test]
    fn deadlines_read_as_a_person_says_them() {
        let today = "2026-11-04".parse().expect("date");
        assert_eq!(due_label("2026-11-04", today), "Due today");
        assert_eq!(due_label("2026-11-05", today), "Due tomorrow");
        assert_eq!(due_label("2026-11-15", today), "Due 15 Nov");
        assert_eq!(due_label("2027-01-02", today), "Due 2 Jan");
        assert_eq!(due_label("2030-11-15", today), "Due 15 Nov 2030");
        assert_eq!(due_label("2025-11-15", today), "Was due 15 Nov 2025");
        assert_eq!(due_label("2026-11-15T17:30", today), "Due 15 Nov, 17:30");
        assert_eq!(due_label("2026-11-05T09:00", today), "Due tomorrow, 09:00");
        assert_eq!(due_label("2026-11-03", today), "Was due yesterday");
        assert_eq!(due_label("not a date", today), "Has a deadline");
    }

    #[test]
    fn displayed_text_has_no_carriage_returns_for_the_input_to_draw() {
        assert_eq!(display_text("one\r\ntwo\rthree\n"), "one\ntwo\nthree\n");
        assert_eq!(display_text("Bonjour · 世界"), "Bonjour · 世界");
    }

    #[test]
    fn received_dates_use_declared_zone_across_the_autumn_clock_change() {
        // Two UTC instants map to the repeated Paris 02:30, with distinct offsets.
        let before = chrono::DateTime::parse_from_rfc3339("2026-10-25T00:30:00Z")
            .expect("instant")
            .timestamp();
        let after = before + 3600;
        assert_eq!(date(before, "Europe/Paris"), "25 Oct 2026, 02:30 CEST");
        assert_eq!(date(after, "Europe/Paris"), "25 Oct 2026, 02:30 CET");
        assert_eq!(date(after, "UTC"), "25 Oct 2026, 01:30 UTC");
        assert_eq!(date(i64::MAX, "UTC"), "Date unavailable");
    }
}
