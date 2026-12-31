# How Mailstronaut works

This is what holds across the code, and why. What a single file does is written at its top.

## What it is, and is not

A local email client. Mail, search, priority and translation stay on the computer, and nothing is
reported to anybody. There is no server part, no telemetry, and no model or picture is downloaded
unless the user set that up.

It is not a calendar, an address book or a tool for encrypted mail. An invitation is mail: it is
shown and answered, and the event is handed to the calendar program of the desktop. The database notes which
event a message is about (`store/events.rs`), so an invitation says so when a later message cancels or
changes it.

## The parts

| Crate | |
| --- | --- |
| `mailstronaut` | The application. Views use GPUI Kit's components; check its catalogue before drawing something new. |
| `mailstronaut-core` | The database and everything decided from it: conversations, moves, drafts, reminders, synchronization. |
| `mailstronaut-mail` | Connections: IMAP, SMTP, OAuth, TLS, the keyring. It knows nothing of the database. |
| `mailstronaut-render` | Turns the HTML of a message into pixels. |
| `mailstronaut-search` | One index of words (Tantivy) and one of meanings (USearch). Both can be deleted and are rebuilt, as is one whose files turn out to be damaged. |
| `mailstronaut-models` | Runs the language models on the CPU with Candle, and trains the classifier. |
| `mailstronaut-priority` | The rules for attention and deadlines, as pure functions. |
| `mailstronaut-spelling` | Spelling with the Hunspell dictionaries that are installed. |
| `mailstronaut-modal` | What a key means when text is edited as in Helix or Vim, with the engines of `helix-core` and `modalkit`. It knows nothing of the window. |
| `mailstronaut-config` | Reads, checks and writes the configuration and the shortcuts, with Snix as the Nix evaluator. |

`unsafe` is forbidden in all of them.

### Threads

- **The window's thread** only lays out and draws. Nothing on it reads a file, waits or computes for
  long.
- **The database has a thread of its own** (`core/worker.rs`). Others send it operations and wait
  for the answer. There is no lock to hold, and a transaction never spans a network request.
- **The open message has a thread of its own** (`html_worker.rs`), because laying out a page can
  take long.
- **Everything that waits** runs on one Tokio runtime.
- Two things run in a **child process** of the same program with limits on time and memory, because
  their input can make them recurse or grow without end: evaluating a configuration, and grouping
  messages into conversations.

Work that can become outdated carries a number or a token, and its answer is dropped if the view has
moved on. Leaving a view cancels what it asked for, but never something already decided, such as a
message being sent.

## Mail on this computer

The data directory has the database `mail.sqlite3`, whose tables `store/schema.sql` describes, and
the original messages as files named by their hash. A message is written to its file first and then
mentioned in the database, so a crash leaves at most a file that nobody mentions. None of it is
encrypted; that is left to the disk.

- **A message is known by its folder, UIDVALIDITY and UID**, never by its Message-ID, which can
  repeat. Gmail's own identifier joins the copies that one message has under several labels.
- **The database is the only truth.** The search indexes, the conversations and what the models made
  of a message are derived from it, through queues in the same transactions as the mail. They can
  lag, but not disagree.
- **An older database is upgraded** in one transaction, after a copy was put into `backups/`. A
  newer one is refused and left alone.

### Conversations

Messages belong together by their `References` and `In-Reply-To` headers, or by Gmail's thread.
Equal subjects are not enough. Conversations never span accounts, and count messages in Sent and
Archive as well. When two of them turn out to be one, the older identity stays, so that a reminder
still finds its message.

## Keeping up with the server

One loop for each account fetches new mail and changed flags first, then works back through each
folder's history, a window at a time. The position is stored with the mail it stands for, so an
interruption repeats nothing. IDLE wakes the loop when mail arrives; otherwise it looks every five
minutes.

Each pass covers the inbox, the folders with a role such as Sent or Archive, the folder that is
open, and those of one's own. One STATUS question tells whether anything in a folder changed since the last
pass, and only then is it opened. A pass begins with the newest messages of each. If more arrived than a few pages hold, or a pass is
interrupted before they meet the mail that is known, the gap is written down and the walk through the
history starts again from there.

**News** is mail that arrived in the inbox or a folder of one's own after the folder was known, so the first
download of a folder announces nothing.

**No answer is not an empty answer.** A server that refuses something, or a connection that breaks in
the middle, leaves the mail in the list as it is. The IMAP library passes over a refusal at the end of an
answer, so `imap/answers.rs` reads the answers to LIST, FETCH and SEARCH itself. If a page is refused, its
messages are asked for one by one, and only the one at fault is left for later. What a server no longer lists in a folder is
taken out of that folder only after a complete answer. A folder that is gone is forgotten with the changes
that waited for it, while the original messages stay.

**Reading changes nothing on the server.** Bodies are fetched with `BODY.PEEK`, and a message is
marked as read only when somebody opened it and it was shown (`read_gate.rs`). Lists, search,
previews, the models and an assistant never mark anything.

**Rules sort a message once.** Each folder that is an inbox remembers from which UID on mail is new, and
each message whether it was sorted. `store/sorting.rs` queues the move and notes both in one transaction, also
when no rule fits, so an interruption sorts nothing twice and what was moved back stays. The move is an ordinary one, but
without the seconds for Undo. Sorting what is there already takes the same way, fifty messages at a time.

**What the user does shows at once** and waits in the database until the server has done it, also
across a restart. A move waits a few seconds first, for Undo, and for the marks of its message. If
the server refuses, the message comes back and the refusal is shown; the other changes and new mail
go on. Marks go to the server for many messages at a time, and moves one by one. Each of the two goes on for 15 seconds in a
pass, so that a large backlog does not keep new mail waiting. Messages are removed from a folder by their UID only, so that mail another program marked as
deleted is safe.

## Sending

A draft is saved while it is written. On sending, it is frozen: the exact bytes and the Message-ID
are stored before the server is asked, and never change again.

SMTP cannot promise that a message is sent exactly once, because the connection can break after the
server took it. Such a message is marked as **Delivery unknown**, and only the user decides to send
it again. Putting a copy into Sent is a separate step, whose failure never sends anything twice.

Only Cancel stops a message on its way. When the last window is closed, the program stays until the
server has answered.

## Leaving a mailing list

`mime/unsubscribe.rs` reads what `List-Unsubscribe` offers, and in this order the button beside the sender
uses it: one request over HTTPS (RFC 8058), a message that the user still has to send, or a page in the browser. The
request goes to public addresses only, carries nothing but the words of the standard, and follows no redirection.
Before a request or a page the user is told the name of the computer, because these headers can say
anything: their signature is not checked. Mail in Junk has no such button, as an answer
tells its sender that somebody reads it.

## Showing a message

Every message is HTML from a stranger. `ammonia` removes what is not text, layout or a picture, and
Blitz lays the rest out. There is no JavaScript, and the renderer has no way to open a file or a
connection: pictures come only from the message itself, or from the web after the user asked for
them, or allowed them for the sender or the website. Only the visible part is drawn, as pixels that the window shows like any picture. Plain text
goes the same way, so there is one reader.

In the dark theme the colours of a message are adapted while it is painted, except in pictures and
where the sender already provides dark colours. [RENDERING.md](RENDERING.md) has the details and
limits.

## What needs attention

A model judges what a message wants, and rules decide what follows from that
([CLASSIFIER.md](CLASSIFIER.md)). A message is at the top as long as all of this holds, checked anew
each time the list is read:

- it is in an inbox or a folder of one's own, and was found to want something,
- its time has not passed, and it was neither dismissed nor answered,
- it is unread, or has a deadline.

A date is taken for a deadline only when its words leave no doubt: "5.30" may be a time, and what
stands below "On … wrote:" or Outlook's "From:" was written by somebody else.
A deadline without a time lasts to the end of that day. A date the user corrected always wins.
Marking a message as unread does not bring it back.

The models only ever produce an opinion. They cannot open, move, answer or fetch anything.

## Reminders and the background

A reminder is a time in the database. A loop sleeps until the next one, so nothing is lost when the
computer sleeps or the application is not running: it is shown at the next opportunity. One that the
desktop refuses stays due and is offered again after half a minute. The
notification has a fixed identity, so showing it again after a crash replaces it.

The program claims its name on the session bus before anything else. A second launch, a `mailto:`
link or a clicked notification goes to the one that runs. With `background.enabled`, closing the
window drops the connection to the display and keeps mail and reminders going; `lifecycle.rs` opens
the next window. A lock on the data directory makes sure that only one process ever writes to it.

## Assistants

`mailstronaut mcp` speaks the Model Context Protocol to an assistant and passes its questions to the
running application over the session bus. What it can ask is the list in `assistant.rs`: search,
read, and write drafts. It is off unless the user allows it. Mail can contain text written to
mislead an assistant, so there is no way for it to send, move or delete.

## Configuration

The file is Nix, evaluated without access to anything outside itself. An invalid one changes
nothing: the last valid one stays, and the message names the line or the setting but never a value,
which could be somebody's address. Changes that wait for the server belong to an account by its
address, login name and server, so that they outlast every other change to it. Settings writes only to a file that Mailstronaut created, and
only if it still says what was shown. Credentials are never in it.
[CONFIGURATION.md](CONFIGURATION.md)

## Keyboard

Every shortcut is a binding of GPUI, in one table (`keymap/table.rs`) with the ones of the modes, and
nothing else in the code names a key: tooltips ask for the keys that a command has now. `keymap.nix`
goes over the table, and all of it is bound again when the file changes. So the list in Settings shows
what is really bound, together with what Kit brings along.

In the text of a message, Kit's text area keeps the text, the selections and Undo. While keys are
commands, they go to `composer/modal.rs`. It hands the text and the selections to Helix or Vim and gives
the changes back to the text area, in the same way as a list is edited, so emphasis and Undo hold for
both. Moving by lines as they are on the screen is left to the text area, as only it knows them. In
insert mode the text area takes the keys by itself, with spelling, lists and input methods.