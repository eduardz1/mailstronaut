<img src="assets/icon.svg" alt="" width="96">

# Mailstronaut

An email client for Linux that keeps your mail, and everything it works out about it, on your
computer. It is written in Rust with [GPUI Kit](https://crates.io/crates/gpui-kit) and
[Blitz](https://github.com/DioxusLabs/blitz), runs on Wayland, and is configured with Nix.

![The inbox, with what needs attention at the top and a conversation open beside it](docs/images/inbox.png)

- **One inbox** for all accounts: Gmail, iCloud and any server with IMAP and SMTP. Mail reads as
  conversations, and works offline.
- **What needs attention comes first.** A small language model on your computer recognises mail that
  wants something from you, and finds the date it wants it by. The mail leaves the top of the list when
  the date has passed, or you have answered or dismissed it. [How it works](docs/CLASSIFIER.md)
- **Search** forgives typos, and also finds mail about what you typed, in other words or another
  language. [How it works](docs/SEARCH.md)
- **Mail looks right in the dark theme**, and loads nothing from the web until you ask.
- **Remind me** brings a message back when you want it.
- **Writing** has formatting, address suggestions, and spelling in several languages at once.
- **Shortcuts** can all be changed, in Settings or in a Nix file, and messages can be written with the
  keys of [Vim or Helix](docs/CONFIGURATION.md#vim-and-helix).
- **Translation** of what you read and write, on your computer.
- **Invitations** to meetings can be answered with one click.
- **An assistant** such as Claude Code can search your mail and draft answers in the composer, if you
  allow it. It cannot send.

[PRIVACY.md](PRIVACY.md) says what is stored, and what Mailstronaut connects to.

## Install

It needs a Wayland session on x86-64 Linux and a keyring, as GNOME, KDE and most desktops have. To try it
with made-up mail:

```sh
nix run github:eduardz1/mailstronaut -- --demo
```

With Home Manager, add `mailstronaut.url = "github:eduardz1/mailstronaut";` to the inputs of your flake, and:

```nix
{ inputs, pkgs, ... }:
{
  imports = [ inputs.mailstronaut.homeManagerModules.default ];
  programs.mailstronaut = {
    enable = true;
    mutableSettings = true; # accounts and preferences can also be changed in the application
    dictionaries = with pkgs.hunspellDicts; [ en_GB-ise fr-moderne ];
    translations = [ "fr-en" "en-fr" ];
  };
}
```

Then open Settings (Ctrl+,) and add an account. Gmail needs
[a registration with Google](docs/CONFIGURATION.md#registering-a-google-client) first, once.
[CONFIGURATION.md](docs/CONFIGURATION.md) has all options.

A [Flatpak](flatpak/README.md) can be built from this repository. It is not published yet.

## Keys

These are the most important ones. Settings → Keyboard has all of them and changes them.

| | |
| --- | --- |
| F1 | show and change the shortcuts |
| Ctrl+K, Escape | search, and leave it |
| Ctrl+N | write a message |
| Alt+R, Alt+A, Alt+F | reply, reply to all, forward |
| Alt+Down, Alt+Up | read the next or the previous conversation |
| Alt+E, Delete, Alt+J | archive, move to trash, take for spam or not |
| Alt+U, Alt+S | mark as read or unread, star |
| Alt+T | translate |
| Ctrl+Enter | send |
| Ctrl+B, Ctrl+I, Ctrl+U | bold, italic, underline; "- " and "1. " begin a list |
| Up, Down, Enter | go past mail in the list, and open it |
| Shift+Up, Shift+Down | choose several conversations, as Ctrl and Shift with a click do |
| Ctrl+A | choose everything in the list |
| Ctrl+1, Ctrl+2, Ctrl+3 | inbox, drafts, reminders |
| Ctrl+R | check for mail |
| Ctrl+Q | quit, also when the window is set to leave it running |

## Development

```sh
nix develop                  # everything needed to build
cargo run -- --demo          # made-up mail, no accounts, no network
bash ci/check.sh             # formatting, lints and tests
nix build                    # the package
```

| Crate | |
| --- | --- |
| `mailstronaut` | the application: windows, notifications, the assistant's server |
| `mailstronaut-core` | the database, synchronization, conversations, what is in a message |
| `mailstronaut-mail` | IMAP, SMTP, signing in, the keyring |
| `mailstronaut-render` | draws the HTML of a message |
| `mailstronaut-search` | the search indexes |
| `mailstronaut-models` | runs the language models, and trains the classifier |
| `mailstronaut-priority` | the rules for attention and deadlines |
| `mailstronaut-spelling` | spelling |
| `mailstronaut-modal` | the keys of Vim and Helix |
| `mailstronaut-config` | the configuration file and the shortcuts |

More in [ARCHITECTURE.md](docs/ARCHITECTURE.md), and on [backups and upgrades](docs/MAINTENANCE.md).

## Licence

GPL-3.0-only. Dependencies, bundled models and icons keep their own licences.
