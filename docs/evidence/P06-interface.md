# Making the interface pleasant

23 December 2026. After a review of the whole application, its interface was reworked in
four steps. Each was driven in the private Wayland session of
[P06-daily-use.md](P06-daily-use.md), with synthetic mail only.

## 1. Moving through mail

| Found | Now |
| --- | --- |
| Archiving left an empty pane | The next conversation opens, or the previous one at the end of the list. |
| A search was hard to leave | Escape clears it with its filters. Choosing Inbox, an account or a folder shows all of it, not an earlier search in it. |
| Delete did nothing | It moves the message to Trash, in the list and in the message. Keys act on the highlighted row while the list has the keyboard. |
| "Moved to Archive" covered Compose | Such notes appear at the bottom, away from every button. |
| The priority box was a paragraph | One line, such as "Reply by tomorrow", with Remind me, Change date and Dismiss. The reasons are in its tooltip. |
| Reading a message made its deadline disappear | It stays in the list and in "Needs attention" until the date passes, it is answered or it is dismissed. |

![The next message after Delete](artifacts/p06-interface/next-after-trash.png)

![A deadline in one line](artifacts/p06-interface/deadline-line.png)

## 2. Conversations with the answer inside them

| Found | Now |
| --- | --- |
| Messages of a thread were in a small list which cut them off | One page: earlier messages are lines, the newest is open, and long middles fold into "2 more messages". |
| Every reply repeated the whole conversation | Quoted messages fold behind "…", in the message and in the list's previews. |
| Reply replaced the page that was being answered | The reply is written in a panel under the conversation, whose height can be changed. "Write on a full page" gives it the window. |
| The composer was a form of boxes | Quiet header lines, the text, and a bar with Send, attachments and what is saved. |
| An unfinished reply could only be found in Drafts | Its conversation offers "Continue your reply". |

A reply that cannot be sent is reported where it was written, with a button to the outbox.
This was found by sending in the test session, which has no SMTP server: at first the panel
closed without a word.

![A reply under its conversation](artifacts/p06-interface/reply-in-place.png)

![An older message open, dark theme](artifacts/p06-interface/conversation-dark.png)

## 3. Looks, and writing with emphasis and lists

| Found | Now |
| --- | --- |
| A title bar and a search bar took two rows | One bar with Compose, search and the window's buttons. |
| Black was the colour of everything important | One blue for what is chosen, unread or the main action, in both themes. |
| Every folder of every account was listed | Accounts start folded and show how much is unread. |
| Rows were three lines of text | Initials of the sender, a paper clip for files, and headings from "Today" to "November 2025". |
| A greyed Links button on mail without links | It is there only when there are links. |
| The composer knew only plain text | Bold, italic, underline, strikethrough, bulleted and numbered lists, by button or while typing. |

Lists are made by typing: "- " becomes a bullet, numbers stay in order when an item is added,
and Tab nests. Undo brings text back with its formatting, and so does reopening a draft.
Formatted mail is sent with the same words in plain text beside it; both parts were read back
with an independent decoder in the tests, with and without attached files.

Mail cached before this version is searched for files in the background, ten messages at a
time from the newest on.

![The mailbox](artifacts/p06-interface/mailbox-light.png)

![The mailbox, dark theme](artifacts/p06-interface/mailbox-dark.png)

![Writing with emphasis and lists](artifacts/p06-interface/formatting.png)

## 4. Narrow windows, and several messages at once

| Found | Now |
| --- | --- |
| At half a screen the message had 310 px and its buttons were cut off | Below 1060 px the folders move behind a button with the mailbox's name. |
| At 620 px a message could not be read at all | Below 820 px the list and the message take turns, and so do drafts and the editor. Back and Escape return. |
| Every message had to be archived by itself | Ctrl+click, Shift+click, Shift+arrows and Ctrl+A choose several; a bar below the list archives, trashes, moves, marks or stars them, with one Undo. |
| "Mark read" on a conversation read only its newest message | From the list it reads the whole conversation. |
| Opening a reply and leaving it kept an empty draft | Only a draft that was written in is kept. |
| Tab after a recipient stopped at "Cc Bcc", and a space there opened them | Tab goes to the subject. |

The bar was first above the list, where it pushed the next row to choose away from the
pointer. Moving to a folder needs messages of one account, because folders differ between
accounts. While checking this, a reply put away quickly did not offer "Continue your reply":
the drafts were listed before the last one was saved. They are now listed after it.

![Several conversations selected](artifacts/p06-interface/several.png)

![Half a screen](artifacts/p06-interface/half-width.png)

![A narrow window: list in dark, message, folders](artifacts/p06-interface/narrow.png)

## 5. The scripted checks on the new layout

The GUI scripts in `experiments/` click fixed positions, so they were moved to the new layout
and run against the local mail servers with synthetic mail. These passed on 23 December 2026:
forwarding, sent copies, discarding, identities, composing, attachments, large
mail, delivery, send failures, search, search by meaning, filters, moving and marking (on servers with and without `MOVE`, and with
neither `MOVE` nor `UIDPLUS`), older mail, history, sync of one and of two
accounts, connection faults, waiting for new mail, background sync, saving a password,
notifications, and priority with its deadline
correction and context variants. Delivery sends a message with bold text over SMTP and checks
the received formatted and plain parts.

| Found | Now |
| --- | --- |
| A deadline in 2030 was shown as "Due 15 Apr" | The year is shown when the date is more than about six months away. |
| "Attachment saved." and "Opening link…" appeared above the message and pushed it down, so the next click missed | Passing messages appear in a notification, and a link that opens says nothing. |
| A search said "No matches" while mail with the same meaning was still being looked up | It says that it is still searching. |
| An account without a password was called "Ready" | The page says only when mail is checked. |
| Warnings were pale yellow on white | They are dark amber in the light theme. |

![A deadline with its year](artifacts/p06-interface/deadline-year.png)

![A notice that leaves the message in place](artifacts/p06-interface/notice.png)

The conversation and inbox scripts of P04 and P06 drive an older X11 build and were not run.
