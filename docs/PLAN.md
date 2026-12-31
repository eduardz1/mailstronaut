# Plan for v0.1.0

What Mailstronaut has to be, and what is still open. What is done is described in
[ARCHITECTURE.md](ARCHITECTURE.md) and the git history has how it came to be.

## Requirements

- A client people can choose for their daily mail, instead of Thunderbird: quick to scan, dependable
  when something fails, comfortable with several accounts. Little code and few features, done well.
- **Rust only**, with GPUI Kit and Blitz. Native Wayland, without X11. Standard GPUI Kit components
  wherever one fits ([INTERFACE.md](INTERFACE.md)). A dark theme that also works for HTML mail.
- **Everything stays local whenever possible.** Search, priority and translation run on this computer
  only. Nothing is loaded from the web for a message unless the user asks.
- **Accounts:** Gmail, iCloud, and any server with IMAP and SMTP, such as those of INRIA and UPPA.
- **One inbox** for all accounts, and conversations. A message is read only when somebody opened it.
- **Search** that forgives typing mistakes and also finds mail by its meaning, across languages.
- **What needs attention first**, with its deadline visible, until the deadline has passed.
- **Rules that sort mail into folders**, made from a message without knowing about headers, and for the mail that is
  there already as well. What is out of the ordinary or meant for the reader still asks for attention there.
- **Remind me**, which also works after the window was closed, if the user wants that.
- **Writing** with simple formatting, attachments, address suggestions, and a spelling check in several
  languages at once.
- **Every shortcut can be seen and changed**, in Settings or in a Nix file, and messages can be written with
  the keys of Vim or Helix.
- **Translation** of mail and drafts, between any two languages whose models are installed.
- **Assistants** may search, read and write drafts if the user allows it. Only the user sends.
- **Invitations** can be answered with one click. The calendar itself is left to other programs.
- **Pictures of people** beside their mail, if the user wants them looked up.
- **Nix first:** the configuration is a Nix file that Home Manager can own, and Settings can export to
  it. Distribution with Nix and Flatpak, and checks on GitHub in a minimal Nix container.
- Models trained here can be rebuilt, bit for bit, from data and code in this repository.

## Open before the release

With real accounts:

- [x] Attachments sent, received and forwarded with Gmail, iCloud, INRIA and UPPA.
- [x] An invitation from Google Calendar, whose organiser sees the answer.
- [ ] The same with an invitation from Outlook.
- [x] What happens when consent at Google was withdrawn or has expired. Tried with a server of our own that
  forgets the consent, not with Google.

On a real desktop. What is open here passes in a private test session only, with the dialogs of GTK for files:

- [ ] Saving, opening and attaching files, "Open in calendar" and exporting the settings, through the
  portals of the desktop; also when the user cancels.
- [x] A keyring that is still locked after login. Tried with the keyring and the dialog of GNOME.
- [ ] Reminders: the buttons of the notification, notifications that are switched off, waking from
  sleep, starting at login.
- [ ] A clicked notification or `mailto:` link brings the window to the front. It may take the focus
  when it was closed. When it is open, GPUI can only ask for attention, so the desktop may not do it.
- [x] Reopening the window, also while a keyboard has no layout yet. The packages carry a
  [correction of GPUI](../third-party/README.md) for that.

Flatpak:

- [x] Refresh the hashes of the source archives and build the current version
  ([flatpak/README.md](../flatpak/README.md)).
- [x] In the sandbox: adding an account, the keyring, files, running in the background, the local model, and a
  configuration that is read-only.
- [x] In the sandbox: notifications, signing in with the browser, and a desktop that refuses to let it run in the
  background. A stand-in answered for the desktop, the browser and Google.

For the release:

- [ ] One ordinary day of mail with the finished build: finding, reading, answering, attaching, a
  reminder, being offline. Write down what is worse than in Apple Mail or Thunderbird.
- [x] The licences of the libraries and models that are shipped, in the packages.
- [ ] The user's permission to publish and sign, and then the tag.

## Known limits

Good to improve, but no reason to wait:

- Everybody has to register their own client with Google to use Gmail. Shipping one registration for
  all needs a review by Google.
- The Vim mode has no `:` commands and no objects for sentences and tags; the Helix mode has no macros and
  no list of jumps ([CONFIGURATION.md](CONFIGURATION.md#vim-and-helix)).
- A screen reader gets a message as one text, without its headings, tables and links.
- Search by meaning also finds something for subjects that no mail is about ([SEARCH.md](SEARCH.md)).
- Rules sort mail only while Mailstronaut runs, and not on the server.
- A request that somebody else has to answer can be taken for one to the reader
  ([CLASSIFIER.md](CLASSIFIER.md)).
- Memory and speed were measured for each part at 100,000 messages, but not for all of them together.
- Removing an account does not promise that its bytes cannot be recovered from the disk.
- Of the checks that open a window, only the one for speed runs on GitHub. The others in `checks` are run by
  hand.

Left out on purpose: a calendar, encrypted and signed mail, drafts on the server, deleting mail for
good, and servers that only offer outdated TLS, such as PoliTO's.
