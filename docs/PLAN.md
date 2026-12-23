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
- **Remind me**, which also works after the window was closed, if the user wants that.
- **Writing** with simple formatting, attachments, address suggestions, and a spelling check in several
  languages at once.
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
- [ ] What happens when consent at Google was withdrawn or has expired.

On a real desktop. All of this passes in a private test session only, with the dialogs of GTK for files:

- [ ] Saving, opening and attaching files, "Open in calendar" and exporting the settings, through the
  portals of the desktop; also when the user cancels.
- [ ] A keyring that is still locked after login.
- [ ] Reminders: the buttons of the notification, notifications that are switched off, waking from
  sleep, starting at login.
- [ ] A clicked notification or `mailto:` link brings the window to the front. GPUI can only ask for
  attention so far, so the desktop may not do it.
- [ ] Reopening the window. In the test session GPUI crashes if the keyboard has no keymap
  (`gpui_platform_linux`, `wayland/client.rs`).

Flatpak:

- [x] Refresh the hashes of the source archives and build the current version
  ([flatpak/README.md](../flatpak/README.md)).
- [x] In the sandbox: adding an account, the keyring, files, running in the background, the local model, and a
  configuration that is read-only.
- [ ] In the sandbox: notifications, signing in to Google in the browser, and a desktop that refuses to let it
  run in the background.

For the release:

- [ ] One ordinary day of mail with the finished build: finding, reading, answering, attaching, a
  reminder, being offline. Write down what is worse than in Apple Mail or Thunderbird.
- [ ] The licences of the libraries and models that are shipped, in the packages.
- [ ] The user's permission to publish and sign, and then the tag.

## Known limits

Good to improve, but no reason to wait:

- Everybody has to register their own client with Google to use Gmail. Shipping one registration for
  all needs a review by Google.
- A screen reader gets a message as one text, without its headings, tables and links.
- Search by meaning also finds something for subjects that no mail is about ([SEARCH.md](SEARCH.md)).
- A request that somebody else has to answer can be taken for one to the reader
  ([CLASSIFIER.md](CLASSIFIER.md)).
- Memory and speed were measured for each part at 100,000 messages, but not for all of them together.
- Removing an account does not promise that its bytes cannot be recovered from the disk.
- The checks on GitHub do not open a window. The scripts in `checks` that do are run by hand.

Left out on purpose: a calendar, encrypted and signed mail, drafts on the server, deleting mail for
good, and servers that only offer outdated TLS, such as PoliTO's.
