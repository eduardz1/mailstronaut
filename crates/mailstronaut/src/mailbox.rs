//! The list of conversations. Selecting one does not mark it as read.

pub mod cells;
pub mod dates;
mod delegate;
mod glide;
mod home;
mod jump;
mod shape;
mod stage;

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
};

use gpui::base::SelectionKey;
use gpui::component::{IndexPath, list::ListState};
use gpui::{App, Context, Pixels, Window, px};
use mailstronaut_core::mime::Headers;
use mailstronaut_core::store::{analysis::PriorityItem, folders::FolderRole, moves::Source};
use mailstronaut_mail::imap::FlagChange;
use mailstronaut_search::excerpt::BodyExcerpt;

use crate::{faces::Faces, workspace::Opened};

pub use cells::menu;
use dates::{date_heading, mailbox_today};
pub use home::follow_open;
pub use jump::{Jump, jump};
pub use shape::{Shape, reshape};
pub use stage::{Seen, set as set_stage, stage};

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
    /// Which copies are moved, if not those in the place that is shown.
    pub source: Option<Source>,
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
            source: None,
        }
    }
}

impl Row {
    /// A message that is in no folder now.
    pub fn alone(account: String, id: i64, headers: &Headers) -> Self {
        let from = headers.from.first();
        let address = from.and_then(|from| from.address.clone());
        let name = from.and_then(|from| from.name.clone());
        Self {
            account,
            id,
            conversation: None,
            sender: name.or_else(|| address.clone()).unwrap_or_default(),
            address,
            recipients: None,
            subject: headers.subject.clone().unwrap_or_default(),
            preview: String::new(),
            unread: 0,
            messages: 1,
            received_at: headers.date.unwrap_or_default(),
            seen: true,
            starred: false,
            files: false,
            expires_at: None,
            source: None,
        }
    }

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
    /// The open message, while the list is read as far as to its row.
    pub reach: Option<Row>,
    /// All is to be chosen as soon as it is read.
    pub all: bool,
}

pub type Dismiss = Rc<dyn Fn(i64, &mut Window, &mut App)>;

pub type RowMenuAction = Rc<dyn Fn(&Row, RowAction, &mut Window, &mut App)>;

#[derive(Clone, Copy)]
pub enum RowAction {
    Open,
    Flag(FlagChange, bool),
    Move(FolderRole),
    /// It is spam, or in Junk that it is not.
    Judge,
    /// Write a rule for mail like it.
    Sort,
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
    pub shape: Shape,
    /// Where the open message is, which takes room from the list.
    pub opened: Option<Opened>,
    pub home: Option<home::Home>,
    pub searching: bool,
    /// The name of the mailbox whose mail this is.
    pub place: String,
    /// Conversations without unread mail are left out.
    pub only_unread: bool,
    /// All that is listed lies in Junk.
    pub junk: bool,
    pub indexing_words: bool,
    /// Mail of this place has never been fetched and is on its way.
    pub fetching: bool,
    /// It has never been fetched, and nothing is on its way.
    pub missing: bool,
    /// What is in this place has been read, even if that is nothing.
    pub seen: bool,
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
    /// The message that is being read. Its row has the light.
    pub open: Option<Row>,
    /// Whether several rows are chosen.
    pub several: bool,
    /// Whether keys go to the list, and so to the row that is selected.
    pub focused: bool,
    pub glide: glide::Glide,
    /// Rows are on their way, and drawn by [`stage`] instead of the list.
    pub staged: bool,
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
        let gone = |place: &IndexPath| {
            self.row(*place)
                .is_some_and(|row| left.iter().any(|gone| gone.same_group(row)))
        };
        let here = self.places().position(|place| gone(&place))?;
        self.places()
            .skip(here)
            .find(|place| !gone(place))
            .or_else(|| self.places().take(here).filter(|place| !gone(place)).last())
    }

    /// The row before or after this one, as they are listed.
    pub fn beside(&self, row: &Row, after: bool) -> Option<&Row> {
        let rows = || (0..self.sections()).flat_map(|section| self.section(section));
        let Some(here) = rows().position(|other| other.same_group(row)) else {
            // It has left the list. The others are still sorted by date around its place.
            let when = |row: &Row| (row.received_at, row.id);
            let newer = |other: &&Row| when(other) > when(row);
            return if after {
                self.items.iter().find(|other| !newer(other))
            } else {
                self.items.iter().take_while(newer).last()
            };
        };
        let there = if after {
            here.checked_add(1)
        } else {
            here.checked_sub(1)
        }?;
        rows().nth(there)
    }

    /// Every row but those which only have to do with a search.
    pub fn all(&self) -> Vec<IndexPath> {
        let related = self.related_section();
        self.places()
            .filter(|place| place.section < related)
            .collect()
    }

    /// The row as it is now. Its conversation may have got another message.
    pub fn current(&self, target: &Row) -> Option<&Row> {
        self.items
            .iter()
            .chain(&self.priority.rows)
            .chain(&self.related)
            .find(|row| row.same_group(target))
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
            self.shape.heading()
        } else {
            px(0.)
        };
        let height = self.shape.row();
        let mut y = px(0.);
        (0..self.sections()).flat_map(move |section| {
            let first = y + header;
            let rows = self.section(section);
            y = first + height * rows.len();
            rows.iter()
                .enumerate()
                .map(move |(row, item)| (item, first + height * row))
        })
    }

    fn anchor(&self, offset: Pixels) -> Option<(Row, Pixels)> {
        if offset >= px(0.) {
            return None;
        }
        self.positions()
            .find(|(_, y)| *y + self.shape.row() > -offset)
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

    const fn is_blank(&self) -> bool {
        self.items.is_empty() && self.priority.rows.is_empty() && self.related.is_empty()
    }

    /// How far the headings push the rows aside.
    const fn indent(&self) -> Pixels {
        if self.has_headings() {
            self.shape.indent()
        } else {
            px(0.)
        }
    }

    fn sections(&self) -> usize {
        self.related_section() + usize::from(self.shows_related())
    }

    /// The list gives every section the first one's header height, so either all of them have
    /// a heading or none does.
    const fn has_headings(&self) -> bool {
        !self.priority.rows.is_empty() || !self.dates.is_empty() || self.shows_related()
    }

    /// What stands over a section, or beside its first row.
    fn heading(&self, section: usize) -> Option<String> {
        if !self.has_headings() {
            return None;
        }
        Some(if section >= self.related_section() {
            "Related".into()
        } else if let Some(group) = section.checked_sub(self.mailbox_section()) {
            self.dates
                .get(group)
                .map_or_else(|| "Matches".into(), |(heading, _)| heading.clone())
        } else {
            "Needs attention".into()
        })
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

    pub fn is_open(&self, row: &Row) -> bool {
        self.open.as_ref().is_some_and(|open| open.same_group(row))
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

/// Make this the only chosen row and have it in sight, or choose none.
pub fn choose(
    list: &mut ListState<Rows>,
    place: Option<IndexPath>,
    strategy: gpui::ScrollStrategy,
    window: &mut Window,
    cx: &mut Context<ListState<Rows>>,
) {
    if list.selected_indices(cx) != place.as_slice() {
        list.set_selected_index(place, window, cx);
    }
    if let Some(place) = place {
        list.scroll_to_item(place, strategy, window, cx);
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
    let seen = !rows.is_empty();
    replace_with_priority(list, rows, Priority::default(), &HashMap::new(), window, cx);
    list.delegate_mut().seen = seen;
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
    let now = std::time::Instant::now();
    let offset = list.scroll_handle().offset().y;
    let height = list.scroll_handle().bounds().size.height;
    let before = list.delegate().before(offset, height, now);
    let anchor = list.delegate().anchor(offset);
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
    let menu = list.right_clicked_index();
    let menu = menu.and_then(|place| list.delegate().row(place).cloned());
    rows.retain(|row| !priority.rows.iter().any(|other| other.same_group(row)));
    let related = std::mem::take(&mut list.delegate_mut().related);
    list.delegate_mut().items = rows;
    list.delegate_mut().set_dates();
    list.delegate_mut().relate(related);
    list.delegate_mut().priority = priority;
    list.delegate_mut().loading = false;
    list.delegate_mut().seen = true;
    list.delegate_mut().more = false;
    let selected: Vec<_> = old
        .into_iter()
        .filter_map(|old| list.delegate().position(old, aliases))
        .collect();
    list.set_selected_indices(selected, window, cx);
    let menu = menu.and_then(|row| list.delegate().position(row, aliases));
    list.set_right_clicked_index(menu, window, cx);
    if let Some(y) = anchor.and_then(|anchor| list.delegate().anchored_offset(anchor, aliases)) {
        let mut offset = list.scroll_handle().offset();
        // Kit would do this only after the rows have begun to go there.
        offset.y = y.max(list.delegate().end(height)).min(px(0.));
        list.scroll_handle().set_offset(offset);
    }
    let scrolled = list.scroll_handle().offset().y;
    list.delegate_mut().move_home(offset, scrolled, aliases);
    let before = if cx.reduce_motion() {
        glide::Before::default()
    } else {
        before
    };
    let offset = list.scroll_handle().offset().y;
    list.delegate_mut().go_from(before, offset, height, now);
    cx.notify();
}

#[cfg(test)]
mod tests;
