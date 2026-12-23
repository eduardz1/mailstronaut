# Live accounts, sending and mail links — 22 December 2026

A debug build of this tree ran in a private headless Wayland session on a copy of the user's
profile, under its own bus name, with the saved credentials read from the desktop keyring through a
filtering proxy. All test mail was sent only between the user's own addresses and moved to Trash
afterwards. Screenshots of these runs contain private mail and were not kept.

| | iCloud | INRIA (Zimbra) | UPPA (Partage) | Gmail |
| --- | --- | --- | --- | --- |
| Sign-in | app password | password, short user name | password | browser OAuth, PKCE and client secret |
| Send, accented and non-Latin text | ok | ok | ok | ok |
| Copies in Sent | 1, appended | 1, appended | 1, appended | 1, saved by the server |
| Receive | ok | ok | ok | ok |
| Read mark reaches the server | ok | ok | ok | ok |
| Star reaches the server | ok | not tried | ok | not tried |
| Archive | not tried | ok, folder created | ok, folder created | ok, to All Mail |
| Send and receive files | ok | ok | ok | not tried |
| Forward with files | received | received and sent | sent | not tried |
| Move or delete | ok | ok | ok | ok |
| Undo before it is sent | not tried | not tried | ok | not tried |

A reply from iCloud reached INRIA in the original conversation. Gmail kept working after a restart
with the refreshed token. Not covered: revoked or expired Google consent, a server that refuses to
create a folder (unit tests only), and PoliTO.

These runs found and fixed:

- A mail between the reader's own accounts could not be answered.
- Suggestions could lag behind fast typing, and a click would add someone from the older list.
- Every message opened and closed unused left an empty draft.
- Searching for a code such as `7f3k` offered unrelated mail, from both typo correction and
  search by meaning.
- Gmail had no archive target, and its folders showed their `[Gmail]/` container.
- The sign-in warning stayed up while mail was already arriving.
- Message identifiers used a reserved domain instead of the sender's.

During the Gmail run the test script opened and archived one unrelated newsletter, because it
clicked a search result unseen. It was moved back to the inbox and marked unread, confirmed by the
server.

## Attachments, forwarding and archiving

A second run used an empty profile with INRIA and UPPA only and fetched one day of mail. A photo, a
3 MB PDF with an accented and Japanese name, and a shell script went from INRIA to UPPA and were
forwarded back. Every copy had the same bytes as the original and the right type, with one copy in
Sent. Neither account had an Archive folder: archiving a test message created it on both servers,
after the Undo window, and moved the message there. The test messages were moved to Trash; the two
folders remain.

This work found and fixed:

- Forwarding dropped the original's files.
- Photos that phones place between paragraphs were neither shown nor listed.
- Sent files were labelled as unknown data, and text files could have their line endings changed.
- Archive did nothing in an account without an Archive folder.
- Sent and Drafts folders showed the reader's own name on every row.

`experiments/p04-sync/archive.sh` and `experiments/p07-compose/forward.sh` repeat this on synthetic
mail.

![A photo inside a message](artifacts/P07-photo-in-message.png)

![A forward with its files](artifacts/P07-forward-files.png)

![Recipients in Sent](artifacts/P06-sent-recipients.png)

## Synthetic GUI checks

With two synthetic accounts on a local Dovecot: suggestions accepted with Tab, Enter and the arrow
keys; a `mailto:` link from a second launch, from a cold start and from inside a message; the hand
cursor over links; and a Google account added from a downloaded registration file.

The discard, identity, attachment, forward and delivery scripts in `experiments/p07-compose` pass
after updating click positions that an earlier header redesign had moved.
`experiments/p05-onboarding/gui.sh` still has old positions and was not completed.

![Recipient suggestions](artifacts/P07-recipient-suggestions.png)

![Google registration](artifacts/P05-google-registration.png)

## Attachments on iCloud — 23 December 2026

The same three files went from iCloud to INRIA and were forwarded back, again with an empty profile
holding only these two accounts and one day of mail. Every copy had the bytes and the type of the
original, and each account kept one copy in Sent. The four test messages were moved to Trash through
the app and both servers confirmed it.

This run found and fixed:

- In the list of a whole account, Archive, Trash and Move did nothing for mail that is only in Sent
  or another folder, because they looked for a copy in the inbox.
- While the files of a forwarded message were being copied, the composer said that no draft was
  open.
