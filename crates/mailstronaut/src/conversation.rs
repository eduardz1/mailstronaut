//! The cached messages of the open conversation, without their bodies. One of them is open;
//! the others are lines above and below it, and only choosing one opens it.

use std::sync::Arc;

use gpui::{Context, Window};
use mailstronaut_core::{
    store::mailbox::Summary,
    worker::{self, Handle},
};
use tokio::runtime::Runtime;

use crate::mailbox::Row;

/// More messages than this are not listed. The rest can still be found by searching.
const MAX_MEMBERS: usize = 500;
const PAGE: u32 = 100;
/// With more earlier messages than this, those in the middle are first one line.
const EARLIER: usize = 3;

/// Every member, oldest first.
async fn members(handle: &Handle, account: String, id: i64) -> Result<Vec<Summary>, worker::Error> {
    let mut rows = Vec::new();
    let mut after = None;
    loop {
        let batch = handle
            .conversation_member_page(account.clone(), id, after, PAGE)
            .await?;
        let full = batch.len() == PAGE as usize;
        after = batch.last().map(Summary::cursor);
        rows.extend(batch);
        if !full || rows.len() >= MAX_MEMBERS {
            rows.reverse();
            return Ok(rows);
        }
    }
}

/// One line of the conversation around the open message.
#[derive(Debug, Eq, PartialEq)]
pub enum Line<T> {
    Message(T),
    /// This many messages, until the reader asks for them.
    Folded(usize),
}

/// Keep the first and the latest of many earlier messages, and count those between.
fn fold<T>(mut earlier: Vec<T>, expanded: bool) -> Vec<Line<T>> {
    if expanded || earlier.len() <= EARLIER {
        return earlier.into_iter().map(Line::Message).collect();
    }
    let latest = earlier.pop();
    let folded = earlier.len() - 1;
    earlier.truncate(1);
    earlier
        .into_iter()
        .map(Line::Message)
        .chain([Line::Folded(folded)])
        .chain(latest.map(Line::Message))
        .collect()
}

pub struct Conversation {
    runtime: Arc<Runtime>,
    handle: Option<Handle>,
    group: Option<Row>,
    members: Vec<Summary>,
    expanded: bool,
    generation: u64,
}

impl Conversation {
    pub const fn new(runtime: Arc<Runtime>) -> Self {
        Self {
            runtime,
            handle: None,
            group: None,
            members: Vec::new(),
            expanded: false,
            generation: 0,
        }
    }

    /// Show the conversation of a message. Returns whether it is another one than before.
    pub fn show(
        &mut self,
        open: Row,
        handle: Handle,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let another = self
            .group
            .as_ref()
            .is_none_or(|group| !group.same_group(&open));
        if another {
            self.clear(cx);
        }
        self.group = Some(open);
        self.handle = Some(handle);
        self.refresh(window, cx);
        another
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        self.handle = None;
        self.group = None;
        self.members.clear();
        self.expanded = false;
        cx.notify();
    }

    pub fn unfold(&mut self, cx: &mut Context<Self>) {
        self.expanded = true;
        cx.notify();
    }

    pub fn refresh(&mut self, window: &Window, cx: &Context<Self>) {
        let (Some(handle), Some(group)) = (self.handle.clone(), &self.group) else {
            return;
        };
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let (account, id) = (group.account.clone(), group.id);
        let job = self
            .runtime
            .spawn(async move { members(&handle, account, id).await });
        cx.spawn_in(window, async move |this, cx| {
            // Without the others, the open message is still all there.
            let Ok(Ok(members)) = job.await else { return };
            _ = this.update(cx, |this, cx| {
                if generation == this.generation && this.members != members {
                    this.members = members;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// What is above and below the open message.
    pub fn around(&self, open: i64) -> (Vec<Line<&Summary>>, Vec<&Summary>) {
        let Some(place) = self.members.iter().position(|member| member.id == open) else {
            return (Vec::new(), Vec::new());
        };
        (
            fold(self.members[..place].iter().collect(), self.expanded),
            self.members[place + 1..].iter().collect(),
        )
    }

    pub fn member(&self, id: i64) -> Option<&Summary> {
        self.members.iter().find(|member| member.id == id)
    }

    /// A member as a message to open.
    pub fn row(&self, member: &Summary) -> Row {
        Row {
            account: member.account.clone(),
            id: member.id,
            conversation: self.group.as_ref().and_then(|group| group.conversation),
            sender: member.sender.clone(),
            address: member.address.clone(),
            recipients: None,
            subject: member.subject.clone(),
            preview: member.preview.clone(),
            unread: u32::from(!member.seen),
            messages: self.group.as_ref().map_or(1, |group| group.messages),
            received_at: member.received_at,
            seen: member.seen,
            starred: member.starred,
            files: false,
            expires_at: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailstronaut_core::{
        store::mailbox::{Flags, Membership},
        threads::Groups,
        worker::Worker,
    };
    use std::num::NonZeroU32;

    #[test]
    fn many_earlier_messages_keep_the_first_and_the_latest_in_sight() {
        let lines = |count: usize, expanded| fold((1..=count).collect(), expanded);
        assert_eq!(lines(0, false), []);
        assert_eq!(lines(3, false).len(), 3);
        assert_eq!(
            lines(5, false),
            [Line::Message(1), Line::Folded(3), Line::Message(5)]
        );
        assert_eq!(lines(5, true).len(), 5);
    }

    #[tokio::test]
    async fn a_long_conversation_is_read_whole_and_oldest_first() {
        let root = tempfile::tempdir().expect("private profile");
        let owner = Worker::open(root.path().to_owned()).await.expect("worker");
        let store = owner.handle();
        store.ensure_account("a".into()).await.expect("account");
        let folder = store
            .ensure_folder("a".into(), "INBOX".into(), true)
            .await
            .expect("folder")
            .id;
        let validity = NonZeroU32::new(42).expect("validity");
        store
            .select_folder("a".into(), folder, validity)
            .await
            .expect("select");
        let mut ids = Vec::new();
        for uid in 1..=205 {
            ids.push(store.cache_message("a".into(), Membership { folder, uid_validity: validity, uid: NonZeroU32::new(uid).expect("uid"), flags: Flags::default() }, i64::from(uid), None, format!("Message-ID: <{uid}@example.test>\r\nSubject: Synthetic\r\n\r\nLocal fixture.").into_bytes()).await.expect("cache"));
        }
        let snapshot = store
            .conversation_snapshot("a".into())
            .await
            .expect("snapshot")
            .expect("projection needed");
        store
            .commit_conversations(
                snapshot,
                Groups {
                    groups: vec![ids.clone()],
                },
            )
            .await
            .expect("project");
        let rows = members(&store, "a".into(), ids[7]).await.expect("members");
        assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), ids);
        assert!(rows.iter().all(|row| !row.seen));
        owner.shutdown().await.expect("shutdown");
    }
}
