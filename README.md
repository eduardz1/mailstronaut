# Mailstronaut

A local-first Rust email client built with **GPUI Kit + Blitz**, for **native
Wayland**. The project is under development; it is not ready to replace a daily
email client. The current roadmap is [docs/PLAN.md](docs/PLAN.md).

The UI uses GPUI Kit's components, assets and light/dark themes.
Blitz lays out passive HTML and AnyRender/Vello CPU paints bounded images for the
native window. HTML resource/privacy and accessibility acceptance are explicit
P01 gates; previous toolkit screenshots are historical evidence.

The retained backend provides native Nix configuration, encrypted credentials,
TLS IMAP/SMTP, offline SQLite/MIME storage, account-local conversations, durable
drafts/attachments, submission state and reminders. Their new GPUI workflows are
tracked separately in the plan. A small language model that comes with the package runs on
this computer only: it puts what needs your attention first, with deadlines, and finds mail
related to a search in other words or languages. There is nothing to set up. See
[how priority works](docs/CLASSIFIER.md) and [how search works](docs/SEARCH.md).
Full background/portal integration remains a goal.

```sh
nix develop
cargo run -- --demo           # synthetic UI/Blitz preview, no accounts or network
cargo run                    # configured local mail cache
cargo run -- config init
cargo run -- config check
bash ci/check.sh
nix flake check --no-update-lock-file --print-build-logs
nix build --no-update-lock-file
```

A Wayland session is required for the window; CLI configuration commands also work
without a display. GUI startup also requires the session D-Bus. Repeated launches
of the same configuration request activation of the existing window; a different
`--config` or demo is refused while it is running. Window activation never opens
mail, and foreground focus remains subject to the Wayland compositor's policy.
On native installations, enable “Keep running after closing” in Settings or set
`background.enabled = true;` in the Nix configuration to retain sync and reminders
after closing the window. Launching again reopens it; Ctrl+Q quits completely.
With that setting enabled, `mailstronaut --background` starts sync and reminders
without a window in an existing Wayland session; a normal launch opens the window.
Flatpak background permission and automatic startup are not implemented yet.
`--demo` never opens the real account store. Cached message
content becomes read only through an explicit successful open, never list/search
refresh or focus. Settings now exposes declared accounts, encrypted password
storage, browser sign-in actions and explicit bounded inbox sync. Offline reading
and last-valid configuration reload have synthetic native Wayland acceptance;
live provider login and real desktop portal acceptance remain open. Drafts,
submission and reminder delivery have synthetic end-to-end checks.

Declare accounts in the native Nix source, open Settings with Ctrl+, and choose
an account to save its password or start sign-in. Automatic sync fetches folder
history in bounded, resumable batches. The status bar shows progress and coverage.
Ctrl+1 returns to the unified inbox and
Ctrl+Shift+R reloads the declaration. Saving credentials never rewrites the Nix
source. Browser-provider and real desktop portal acceptance are still pending.

Home Manager can import `homeManagerModules.default` and declare
`programs.mailstronaut.settings` as native Nix data. Opt-in `mutableSettings` keeps
one writable native source: declarations take precedence on activation and omitted
values survive. Settings → Export to Nix (Ctrl+Shift+E) copies or saves an effective
snapshot, including keyring references. Existing user-authored expressions and
unrelated links require explicit adoption; activation preserves them.
App-owned sources expose staged appearance, sync, notification, timezone and
reminder preferences with Save/Discard. Managed sources stay read-only. A stale
save is rejected; export lets you retain the saved values in your HM declaration.
On a missing source, Settings can create the native configuration and add Google,
iCloud or manual accounts. Save the declaration, then use the account's encrypted
password or browser sign-in controls. Home Manager users can export these values
before adding them to their authoritative account declaration.

The sidebar opens each account's cached mail and individual known folders. Opening
a folder also includes it in synchronization. Cached conversations load as you scroll.
A conversation opens at its newest message, with the others, including your own answers, as
lines above and below it. Choose a line to read that message instead. "…" shows the earlier
message quoted in a reply. Reply opens under the conversation: Ctrl+Enter sends, Escape puts
the draft away. While writing, Ctrl+B, Ctrl+I, Ctrl+U and Ctrl+Shift+X emphasise, and "- "
or "1. " begins a list: Enter goes on with it, Tab nests, Enter on an empty item ends it.
Alt+T translates a message in another language, if a model for it is installed.
The arrow beside the recipients shows all addresses. Folder changes and
paging never mark mail Seen.

The native text reader uses GPUI Kit's read-only multiline component. Use
Ctrl+Shift+T to focus message text, Ctrl+A/C to select/copy, and the usual
Home/End/Page keys to navigate. More → View as plain text opens it for a message. Ctrl+K
focuses search and Escape leaves it. Delete or Alt+D moves a message to Trash, Alt+E archives
it, and the next message opens. To act on several, Ctrl+click or Shift+click them, or use
Shift+Up/Down and Ctrl+A in the list; the same keys then apply to all of them, and Escape
goes back to one. In a narrow window the folders are behind the button with the mailbox's
name, and the list and the message take turns: Escape returns to the list. Ctrl+Shift+D toggles
appearance. Focusing, copying and changing appearance do not open a message or
mark additional mail Seen. Cached HTML opens in a bounded, passive Blitz viewport
with native scrollbars, resize, HiDPI and theme handling. Drag across HTML text
and press Ctrl+C to copy the highlighted passage. Plain-text mail is shown the same
way, so there is no mode to choose. Colors adapt to the dark theme. Remote
resources stay blocked; only validated message-local images are supplied.
Click a web link to open it through the desktop browser portal, or use Links in
the reader toolbar (Ctrl+Shift+L, Enter, arrow keys, Enter). The picker displays
canonical web addresses; file, script and other non-HTTP(S) targets are excluded.
Invalid local images are omitted, and unsupported HTML falls
back to cached text. Some HTML layout and text accessibility cases remain open.

Development uses pinned nightly Rust, Cranelift and Wild; release uses stable
LLVM, thin LTO and one codegen unit. See [delivery](docs/DELIVERY.md) for native
inputs, checks and distribution limitations. All application code is Rust.

Configuration is a directly evaluated `.nix` file, without a TOML conversion or
requirement for a Home Manager adapter. Direct-file composition works today; an
optional native `mutableSettings` module and export-to-Nix workflow use that same
schema. Real Home Manager activation and reimport have passed with a disposable home.
See [configuration](docs/CONFIGURATION.md),
[example](examples/config.nix) and [Home Manager composition](examples/home-manager.nix).
Secrets belong in encrypted storage and must never be put in the Nix store.

Architecture and decisions: [architecture](docs/ARCHITECTURE.md),
[dependencies](docs/DEPENDENCIES.md), [rendering](docs/RENDERING.md),
[interface/component reuse](docs/INTERFACE.md), [search](docs/SEARCH.md),
[classifier](docs/CLASSIFIER.md).

The x86_64 Nix package and pinned Flatpak SDK build have passed private Wayland
checks. Live desktop portals, provider verification and publication remain open.
Current and historical evidence is indexed in [docs/evidence](docs/evidence/README.md).

Project-authored code is GPL-3.0-only; dependencies and bundled assets retain
their respective licenses. See [LICENSE](LICENSE).

What the application stores and connects to: [PRIVACY.md](PRIVACY.md).
