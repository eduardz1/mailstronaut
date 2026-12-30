-- The database of one profile, as `store/schema.rs` creates it. A change to it also needs a step
-- there for the databases that already exist.

-- Accounts keep their data while they are disabled in the configuration.
CREATE TABLE accounts (
 id TEXT PRIMARY KEY NOT NULL,
 -- Which server the cached UIDs belong to. Nothing is changed on any other.
 imap_context TEXT,
 thread_revision INTEGER NOT NULL DEFAULT 0,
 projected_thread_revision INTEGER,
 move_unavailable INTEGER NOT NULL DEFAULT 0 CHECK(move_unavailable IN (0,1))
);

CREATE TABLE folders (
 id INTEGER PRIMARY KEY,
 account_id TEXT NOT NULL REFERENCES accounts(id),
 name TEXT NOT NULL,
 uidvalidity INTEGER,
 is_inbox INTEGER NOT NULL DEFAULT 0,
 role TEXT CHECK(role IN ('sent','drafts','trash','archive','junk')),
 -- The first UID of an inbox that is new mail, and so sorted by the rules.
 sorted_from INTEGER,
 UNIQUE(account_id,name),
 UNIQUE(account_id,id)
);
CREATE INDEX inbox_folders ON folders(account_id,is_inbox);
CREATE UNIQUE INDEX one_folder_per_role ON folders(account_id,role) WHERE role IS NOT NULL;

-- Messages. The original is a file named by its hash. IDs are never used again.
CREATE TABLE messages (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 account_id TEXT NOT NULL REFERENCES accounts(id),
 message_id TEXT,
 subject TEXT NOT NULL DEFAULT '',
 preview TEXT NOT NULL DEFAULT '',
 blob_hash TEXT NOT NULL,
 received_at INTEGER NOT NULL DEFAULT 0,
 sender TEXT NOT NULL DEFAULT '',
 metadata TEXT,
 read_cleared INTEGER NOT NULL DEFAULT 0 CHECK(read_cleared IN (0,1)),
 thread_references TEXT NOT NULL DEFAULT '[]',
 thread_parent TEXT,
 thread_routing_valid INTEGER NOT NULL DEFAULT 1 CHECK(thread_routing_valid IN (0,1)),
 -- What was left on the server, for a message that is too large to keep whole.
 omitted TEXT,
 -- Whether it has files. NULL until it was looked at, also for the event it is about.
 files INTEGER CHECK(files IN (0,1)),
 -- New in the inbox, and not looked at by the rules yet.
 unsorted INTEGER NOT NULL DEFAULT 0 CHECK(unsorted IN (0,1)),
 -- Whether it needs attention, where a rule says so.
 attention INTEGER CHECK(attention IN (0,1)),
 UNIQUE(account_id,id)
);
CREATE INDEX exact_message_copy ON messages(account_id,message_id,blob_hash);
CREATE INDEX inbox_order ON messages(received_at DESC,id DESC);
CREATE INDEX files_unknown ON messages(received_at) WHERE files IS NULL;
CREATE INDEX unsorted_mail ON messages(account_id) WHERE unsorted=1;
CREATE INDEX mail_of_sender ON messages(account_id,sender,received_at);
CREATE INDEX message_answers ON messages(account_id,thread_parent) WHERE thread_parent IS NOT NULL;

-- What each rule did, by what it looks for and where it moves mail to.
CREATE TABLE rules_used (
 account_id TEXT NOT NULL REFERENCES accounts(id),
 rule TEXT NOT NULL,
 messages INTEGER NOT NULL DEFAULT 0,
 last INTEGER NOT NULL,
 PRIMARY KEY(account_id,rule)
);

-- The event that a message invites to or cancels.
CREATE TABLE events (
 message_id INTEGER PRIMARY KEY,
 account_id TEXT NOT NULL,
 event TEXT NOT NULL,
 sequence INTEGER NOT NULL,
 cancelled INTEGER NOT NULL CHECK(cancelled IN (0,1)),
 FOREIGN KEY(account_id,message_id) REFERENCES messages(account_id,id) ON DELETE CASCADE
);
CREATE INDEX event_mail ON events(account_id,event);

-- Where on the server a message is, and its flags there.
CREATE TABLE memberships (
 account_id TEXT NOT NULL,
 folder_id INTEGER NOT NULL,
 uidvalidity INTEGER NOT NULL,
 uid INTEGER NOT NULL,
 message_id INTEGER NOT NULL,
 seen INTEGER NOT NULL DEFAULT 0,
 starred INTEGER NOT NULL DEFAULT 0 CHECK(starred IN (0,1)),
 PRIMARY KEY(account_id,folder_id,uidvalidity,uid),
 FOREIGN KEY(account_id,folder_id) REFERENCES folders(account_id,id),
 FOREIGN KEY(account_id,message_id) REFERENCES messages(account_id,id)
);
CREATE INDEX message_memberships ON memberships(message_id);

CREATE TABLE provider_ids (
 account_id TEXT NOT NULL,
 provider_id TEXT NOT NULL,
 message_id INTEGER NOT NULL,
 PRIMARY KEY(account_id,provider_id),
 FOREIGN KEY(account_id,message_id) REFERENCES messages(account_id,id)
);

-- How far each folder's history has been fetched.
CREATE TABLE backfill (
 account_id TEXT NOT NULL,
 folder_id INTEGER NOT NULL,
 uidvalidity INTEGER NOT NULL,
 context BLOB NOT NULL CHECK(length(context)=32),
 cap_days INTEGER,
 next_before INTEGER,
 total INTEGER,
 reviewed INTEGER NOT NULL DEFAULT 0,
 finished_at INTEGER,
 -- Every UID below this was looked at, or will have been when the pass is finished.
 covered INTEGER NOT NULL DEFAULT 0,
 -- A pass reached the beginning of the folder once.
 fetched INTEGER NOT NULL DEFAULT 0,
 PRIMARY KEY(account_id,folder_id),
 FOREIGN KEY(account_id,folder_id) REFERENCES folders(account_id,id) ON DELETE CASCADE
);

-- Changes made here that the server has yet to hear about: flags, then moves.
CREATE TABLE pending_operations (
 id TEXT PRIMARY KEY NOT NULL,
 account_id TEXT NOT NULL,
 folder_id INTEGER,
 uidvalidity INTEGER,
 uid INTEGER,
 state TEXT NOT NULL,
 message_id INTEGER,
 kind TEXT CHECK(kind IN ('seen','starred')),
 desired INTEGER CHECK(desired IN (0,1)),
 revision INTEGER NOT NULL DEFAULT 1,
 attempt_id TEXT,
 attempt_revision INTEGER,
 attempt_desired INTEGER CHECK(attempt_desired IN (0,1)),
 context TEXT,
 error TEXT,
 attempted INTEGER NOT NULL DEFAULT 0 CHECK(attempted IN (0,1))
);
CREATE UNIQUE INDEX one_flag_intent ON pending_operations(account_id,folder_id,uidvalidity,uid,kind);
CREATE INDEX flags_to_send ON pending_operations(account_id,state,attempted) WHERE kind IS NOT NULL;
CREATE INDEX message_flag_intents ON pending_operations(account_id,message_id,state);

CREATE TABLE pending_moves (
 id TEXT PRIMARY KEY,
 account_id TEXT NOT NULL REFERENCES accounts(id),
 message_id INTEGER NOT NULL,
 folder_id INTEGER NOT NULL,
 uidvalidity INTEGER NOT NULL,
 uid INTEGER NOT NULL,
 destination TEXT NOT NULL,
 context TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN ('pending','submitted','failed')),
 attempted INTEGER NOT NULL DEFAULT 0 CHECK(attempted IN (0,1)),
 attempt_id TEXT,
 -- The end of the time in which it can be undone.
 not_before INTEGER NOT NULL DEFAULT 0,
 UNIQUE(account_id,folder_id,uidvalidity,uid)
);
CREATE INDEX message_moves ON pending_moves(account_id,message_id,state);

-- Memberships as the reader left them, whether or not the server knows yet.
CREATE VIEW effective_memberships AS
 SELECT s.account_id,s.folder_id,s.uidvalidity,s.uid,s.message_id,
  COALESCE(seen.desired,s.seen) AS seen,COALESCE(starred.desired,s.starred) AS starred
 FROM memberships s
 LEFT JOIN pending_operations seen ON seen.account_id=s.account_id AND seen.folder_id=s.folder_id
  AND seen.uidvalidity=s.uidvalidity AND seen.uid=s.uid AND seen.message_id=s.message_id
  AND seen.kind='seen' AND seen.state IN ('pending','submitted','failed')
 LEFT JOIN pending_operations starred ON starred.account_id=s.account_id AND starred.folder_id=s.folder_id
  AND starred.uidvalidity=s.uidvalidity AND starred.uid=s.uid AND starred.message_id=s.message_id
  AND starred.kind='starred' AND starred.state IN ('pending','submitted','failed')
 WHERE NOT EXISTS(SELECT 1 FROM pending_moves m WHERE m.account_id=s.account_id AND m.folder_id=s.folder_id
  AND m.uidvalidity=s.uidvalidity AND m.uid=s.uid AND m.state IN ('pending','submitted'));

-- Conversations. Any change to what they are derived from raises the account's revision.
CREATE TABLE conversations (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 account_id TEXT NOT NULL REFERENCES accounts(id),
 merged_into INTEGER,
 UNIQUE(account_id,id),
 CHECK(merged_into IS NULL OR merged_into<id),
 FOREIGN KEY(account_id,merged_into) REFERENCES conversations(account_id,id)
);
CREATE TABLE conversation_members (
 account_id TEXT NOT NULL,
 message_id INTEGER NOT NULL,
 conversation_id INTEGER NOT NULL,
 PRIMARY KEY(account_id,message_id),
 FOREIGN KEY(account_id,message_id) REFERENCES messages(account_id,id) ON DELETE CASCADE,
 FOREIGN KEY(account_id,conversation_id) REFERENCES conversations(account_id,id)
);
CREATE INDEX conversation_messages ON conversation_members(account_id,conversation_id,message_id);
CREATE TRIGGER thread_message_insert AFTER INSERT ON messages BEGIN
 UPDATE accounts SET thread_revision=thread_revision+1 WHERE id=NEW.account_id;
END;
CREATE TRIGGER thread_message_change
AFTER UPDATE OF message_id,thread_references,thread_parent,thread_routing_valid,received_at ON messages
WHEN OLD.message_id IS NOT NEW.message_id OR OLD.thread_references IS NOT NEW.thread_references
 OR OLD.thread_parent IS NOT NEW.thread_parent OR OLD.thread_routing_valid IS NOT NEW.thread_routing_valid
 OR OLD.received_at IS NOT NEW.received_at BEGIN
 UPDATE accounts SET thread_revision=thread_revision+1 WHERE id=NEW.account_id;
END;
CREATE TRIGGER thread_message_delete AFTER DELETE ON messages BEGIN
 UPDATE accounts SET thread_revision=thread_revision+1 WHERE id=OLD.account_id;
END;

-- Writing: editable drafts, and the exact messages that were sent or wait to be.
CREATE TABLE drafts (
 id TEXT PRIMARY KEY NOT NULL,
 content BLOB NOT NULL,
 account_id TEXT REFERENCES accounts(id),
 revision INTEGER NOT NULL DEFAULT 0,
 updated_at INTEGER NOT NULL DEFAULT 0,
 closed INTEGER NOT NULL DEFAULT 0 CHECK(closed IN (0,1)),
 -- The event it answers an invitation to.
 event TEXT
);
CREATE INDEX editable_drafts ON drafts(account_id,closed,updated_at DESC);
CREATE INDEX answered_events ON drafts(account_id,event) WHERE event IS NOT NULL;

CREATE TABLE draft_attachments (
 draft_id TEXT NOT NULL REFERENCES drafts(id),
 id TEXT NOT NULL,
 name TEXT NOT NULL,
 blob_hash TEXT NOT NULL,
 byte_len INTEGER NOT NULL CHECK(byte_len>=0),
 PRIMARY KEY(draft_id,id)
);
CREATE INDEX attachment_blob ON draft_attachments(blob_hash);

CREATE TABLE outbox (
 id TEXT PRIMARY KEY NOT NULL,
 content BLOB NOT NULL,
 phase TEXT NOT NULL,
 account_id TEXT REFERENCES accounts(id),
 draft_id TEXT REFERENCES drafts(id),
 envelope TEXT,
 message_id TEXT,
 blob_hash TEXT,
 attempt_id TEXT,
 last_error TEXT,
 updated_at INTEGER NOT NULL DEFAULT 0,
 sent_copy TEXT NOT NULL DEFAULT 'pending',
 subject TEXT NOT NULL DEFAULT '',
 uncertain INTEGER NOT NULL DEFAULT 0 CHECK(uncertain IN (0,1))
);
CREATE INDEX account_outbox ON outbox(account_id,updated_at DESC);
CREATE UNIQUE INDEX one_live_draft_submission ON outbox(draft_id)
 WHERE phase IN ('pending','submitting','delivery_unknown','accepted');

-- Reminders outlive the cached copy of their message.
CREATE TABLE reminders (
 id TEXT PRIMARY KEY NOT NULL,
 message_id INTEGER,
 due_at INTEGER NOT NULL,
 state TEXT NOT NULL,
 account_id TEXT REFERENCES accounts(id),
 time_zone TEXT NOT NULL DEFAULT 'UTC',
 generation INTEGER NOT NULL DEFAULT 1 CHECK(generation>0),
 notification_id TEXT,
 attempt TEXT,
 delivered_at INTEGER,
 withdraw_pending INTEGER NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX one_message_reminder ON reminders(account_id,message_id) WHERE account_id IS NOT NULL;
CREATE INDEX reminder_due ON reminders(account_id,state,due_at,id);

-- What the classifier found, and the deadlines the reader corrected.
CREATE TABLE analysis (
 message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
 data BLOB NOT NULL,
 policy INTEGER NOT NULL DEFAULT 0,
 expires_at INTEGER,
 due TEXT,
 dismissed INTEGER NOT NULL DEFAULT 0 CHECK(dismissed IN (0,1))
);
CREATE INDEX analysis_expiry ON analysis(expires_at) WHERE expires_at IS NOT NULL;
CREATE TABLE deadline_corrections (
 message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
 data TEXT NOT NULL,
 due TEXT NOT NULL,
 priority_until INTEGER
);

-- Senders, by their address, and websites whose images are loaded without asking.
CREATE TABLE image_sources (source TEXT PRIMARY KEY NOT NULL);

-- Text to search, and what the indexes of words and of meaning have yet to take from it. Whoever
-- queues a message for the first also queues it for the second.
CREATE VIRTUAL TABLE message_search USING fts5(subject,addresses,body);
CREATE TABLE search_pending (seq INTEGER PRIMARY KEY AUTOINCREMENT,message_id INTEGER NOT NULL UNIQUE);
CREATE TRIGGER search_message_removed AFTER DELETE ON messages BEGIN
 INSERT OR REPLACE INTO search_pending(message_id) VALUES (old.id);
END;
-- Whether the reader lets the model read all of their older mail, once they have answered.
CREATE TABLE older_wanted (only INTEGER PRIMARY KEY CHECK(only=0), yes INTEGER NOT NULL CHECK(yes IN (0,1)));
CREATE TABLE semantic_pending (seq INTEGER PRIMARY KEY AUTOINCREMENT,message_id INTEGER NOT NULL UNIQUE);
CREATE TRIGGER semantic_queued AFTER INSERT ON search_pending BEGIN
 INSERT OR REPLACE INTO semantic_pending(message_id) VALUES (new.message_id);
END;
