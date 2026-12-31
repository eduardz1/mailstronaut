# Configuration

Mailstronaut reads one file: `$XDG_CONFIG_HOME/mailstronaut/config.nix`, usually
`~/.config/mailstronaut/config.nix`. It is a Nix expression, also in the Flatpak, and Nix itself
does not have to be installed. Keyboard shortcuts have a file of their own beside it,
[keymap.nix](#keyboard-shortcuts), and so has each [theme](#themes).

You do not have to write it by hand. Without a file, Settings offers to create one, and from then on
Settings writes your accounts and preferences into it. With NixOS or Home Manager you can declare it
instead, or do both.

## All options

Everything but `schemaVersion` can be left out. An option that does not exist is an error, not ignored.

```nix
let
  personalAddress = "person@gmail.com";
in
{
  schemaVersion = 1;
  timeZone = "Europe/Paris";
  appearance = "system"; # system | light | dark
  animations = "system"; # system | on | off
  theme = {
    # Colours of your own, from themes/NAME.nix beside this file. Omit one for the built-in colours.
    light = "paper";
    dark = "mine";
    opacity = 0.8; # below 1, what is behind the window shows through, blurred; 1 unless set
    opaqueWhenMaximized = true; # even so, opaque while it is maximised or full screen; true unless set
  };

  background.enabled = true; # keep running after the window is closed; false unless set
  notifications = {
    enabled = true;
    showPreview = false; # show what a message says, not only who wrote
  };
  sync = {
    automatic = true;
    # Fetch only mail of the last so many days. Omit it, or write null, for all of it.
    initialDays = null;
    pollSeconds = 300;
  };
  spelling = {
    enabled = true;
    # Hunspell dictionaries to use, by name. Omit it, or write null, to use every installed one.
    dictionaries = [ "en_GB" "fr-moderne" "it_IT" ];
  };
  pictures.enabled = true; # look up pictures of the people who write; false unless set
  assistants.enabled = true; # let assistants on this computer read mail; false unless set
  translation.into = "en"; # the language to read mail in; omit it to follow the desktop
  priority = {
    enabled = true; # show what needs attention first
    maxTtlHours = 168; # the longest mail without a deadline stays in the group
  };
  reminders = {
    # What "tomorrow morning" and "this evening" mean.
    morning = "09:00";
    evening = "18:00";
  };

  accounts = [
    {
      id = "personal-google";
      provider = "google";
      address = personalAddress;
      displayName = "Personal";
      userName = personalAddress;
      aliases = [ ];
      signature = "Person Example\nDepartment of Examples";
      auth = {
        kind = "oauth2";
        provider = "google";
        clientId = "YOUR-REGISTERED-DESKTOP-CLIENT-ID";
        clientSecret = "YOUR-CLIENT-SECRET"; # Google only, from the same downloaded file
        secretRef = "personal-google-oauth";
      };
    }
    {
      id = "personal-icloud";
      provider = "icloud";
      address = "person@icloud.com";
      displayName = "iCloud";
      userName = "person";
      auth = { kind = "password"; secretRef = "personal-icloud-app-password"; };
    }
    {
      id = "university";
      provider = "manual";
      address = "person@univ-pau.fr";
      displayName = "University";
      userName = "login@univ-pau.fr";
      imap = { host = "partage.univ-pau.fr"; port = 993; security = "tls"; };
      smtp = { host = "partage.univ-pau.fr"; port = 465; security = "tls"; };
      auth = { kind = "password"; secretRef = "university-password"; };
      folders = {
        # Only where the server does not say it: inbox, sent, drafts, trash, archive.
        # An archive folder that does not exist is created by the first archived message.
        archive = "Archive";
      };
    }
  ];
}
```

Passwords and tokens are never in this file. `secretRef` is only the name under which the desktop's
keyring keeps them: you enter the password, or sign in, on the account's page in Settings.

The file is pure data: `let`, conditionals, lists and builtins work, but not `import`, `fetchurl`,
`getEnv` or anything else that looks outside the file. `mailstronaut config check` says whether a file is
valid, and `keymap.nix` beside it as well. If it is not, Mailstronaut keeps running with the last valid one and says what is wrong: the line
of a mistake, or the setting that it does not know. A new version is read without disturbing what you are
doing: an account that did not change keeps its page, with what you were typing or signing in to there.

## Themes

A theme is a file in the folder `themes` beside the configuration. `theme.dark = "mine"` uses
`themes/mine.nix` in the dark, and `theme.light` names the one for the light. A file has only the
colours that you want to change:

```nix
{
  accent = "#8ba4b0"; # what is chosen
  unread = "#e46876"; # the dot at unread mail
}
```

[examples/theme.nix](../examples/theme.nix) has every colour, with what each is for and the value that
is built in for the dark. Change the file while Mailstronaut is open, and the window has the new
colours as soon as you come back to it. If something in the file is wrong, a notice says what, and the
built-in colours are used.

- **What you leave out follows from what you set.** With a `page` of your own, the other surfaces are
  made to go with it, and with a `text`, so is the text that is less important. A theme of three or
  four colours is a complete one.
- **Text stays readable.** Text that would have too little contrast on a surface is brought nearer to
  the main text colour.
- **A theme is for the light or for the dark.** Messages are shown on white or on dark paper, so
  `theme.light` has to have a page that is lighter than its text, and `theme.dark` a darker one.

### Transparency

With `theme.opacity` below 1, or "Window opacity" in Settings below 100%, what is behind the window
shows through, blurred. This works the same on every desktop whose compositor offers the Wayland
protocol `ext-background-effect-v1`, or the older one of KDE. On others the window stays opaque. The
protocols say nothing about how transparent a desktop wants its windows, so this is set here. Messages,
and what you write, always have opaque paper behind them.

A window that is maximised or full screen is opaque all the same, because only other windows are behind it.
Where it gets a workspace of its own, `theme.opaqueWhenMaximized = false`, or the switch "Opaque when maximised
or full screen" in Settings, lets the wallpaper show through there too.

## Animations

With `animations = "system"` things move unless the desktop asks for less motion. GNOME and KDE have a
setting for that. With `"off"` nothing moves, also no menu or dialog; only the highlight on a setting
that you searched for still fades. `"on"` shows them whatever the desktop says. It is under Settings →
Appearance too.

## Keyboard shortcuts

Settings → Keyboard (F1) lists every command with its keys and where they work. Search it by name, or
press the keyboard button and then the keys, to see what they do. "Change…" gives a command other keys.
What you change there is written to `keymap.nix`, beside the configuration, with only what differs from
the shortcuts that are built in. You can as well write the file by hand:

```nix
{
  mode = "helix"; # standard | vim | helix
  bindings = [
    {
      context = "MailRows > List"; # where the keys work; leave it out for everywhere
      keys = {
        "e" = "mailstronaut::Archive";
        "g i" = "mailstronaut::ShowInbox"; # one key after the other
        "alt-e" = null; # does nothing any more
      };
    }
  ];
}
```

The file is read again when you come back to the window. If a command, a key or a place in it does not
exist, a notice names it and the other shortcuts still work. If the file as a whole is no valid Nix, the
notice names the line and the shortcuts stay as they were. A later shortcut goes before an earlier one, and yours before all that are built
in. The dialog behind "Change…" shows the name of a command, and [examples/keymap.nix](../examples/keymap.nix)
has more to begin with. These are the places:

| `context` | Where |
| --- | --- |
| `Mailstronaut` | The whole window. |
| `MailRows > List` | The list of mail. |
| `Mailstronaut > MailHtml` | The open message. |
| `Composer` | A message being written, with all its fields. |
| `MessageBody > Input` | Its text. |
| `MessageBody && mode == normal > Input` | Its text in one of the modes: `normal`, `select`, `insert` or `replace`. |

Settings writes the file only if it created it. One that you wrote yourself, or that comes from Home
Manager, is shown and not changed; "Copy as Nix" then gives you the file with the change in it. A file
made by Settings begins with the line `# Mailstronaut editable configuration`. Remove that line to keep
the file for yourself.

### Vim and Helix

With `mode = "vim"` or `"helix"`, or "Editing mode" in Settings, the text of a message is written as in
that editor. It begins in Normal mode, where keys are commands: press `i` to type, and Escape to stop. The
bar says which mode it is in. Escape never leaves the text; Ctrl+L goes to the list. The list and the open
message have the keys to move as well: `j`, `k`, `g g`, `G` or `g e`, Ctrl+D and Ctrl+U, `/` to search,
`l` to open and `h` to go back.

- **Helix** has its motions, selections and many cursors, matching and surrounding, registers, the search and
  `s`, `S`, `K`, `Alt+K` on selections. It has no macros, no list of jumps, and no objects from the syntax
  of a language. Each of its commands is in the list as `helix::…`.
- **Vim** has its motions, operators, counts, text objects, registers, marks, macros, `.` and the search.
  It has no `:` commands and no objects for sentences and tags. A shortcut presses keys of Vim with
  `[ "vim::Type" "d d" ]`.
- **Ctrl+B and Ctrl+I** still make text bold and italic, while Ctrl+U belongs to the mode; the button for
  underlining stays. The other fields, such as the subject, are ordinary ones.
- **Undo** takes back what was typed at once in one step. The clipboard is the register `+`.

## Home Manager

```nix
{
  imports = [ inputs.mailstronaut.homeManagerModules.default ];
  programs.mailstronaut = {
    enable = true;
    settings = {
      appearance = "dark";
      timeZone = "Europe/Paris";
      # accounts = [ … ];
    };
  };
}
```

`settings` takes exactly the options above. The file then belongs to Home Manager, and Settings shows
the preferences without letting you change them. Passwords and sign-in still happen in Settings.

- **`mutableSettings = true`** lets Settings change the file as well. On each activation, what you
  declared wins over what the file says, and what you did not declare stays as you set it. Lists such as
  `accounts` are replaced as a whole.
- **Export to Nix** (Ctrl+Shift+E) copies the current settings, so that you can move what you changed in
  Settings into your declaration.
- **`themes`** has [themes](#themes), each as a file or written out:
  `themes.mine = { accent = "#8ba4b0"; };` together with `settings.theme.dark = "mine"`.
- **`keymap`** has the [shortcuts](#keyboard-shortcuts): `keymap = { mode = "helix"; bindings = [ … ]; };`.
  Settings then shows them without changing them. Leave it out to change them in Settings.
- **`startOnLogin = true`** starts Mailstronaut in the background with your session. It needs
  `settings.background.enabled = true`.

Without the module, link a file yourself:

```nix
home.packages = [ inputs.mailstronaut.packages.${pkgs.stdenv.hostPlatform.system}.default ];
xdg.configFile."mailstronaut/config.nix".source = ./mailstronaut.nix;
```

Mailstronaut never overwrites a file that you wrote or linked yourself. Settings can change only a file
that it created (`managed = false`), or one from `mutableSettings`. Saving there replaces comments and
expressions with their values.

A Flatpak cannot read `/nix/store`, so there the file has to be a copy, at
`~/.var/app/io.github.eduardz1.Mailstronaut/config/mailstronaut/config.nix`.

## Accounts

| Provider | What it needs |
| --- | --- |
| `google` | Sign-in with the browser. You register the application with Google once, see below. |
| `icloud` | An [app-specific password](https://support.apple.com/en-ie/102654). `userName` is the part before the @, or the whole address if Apple refuses that. |
| `microsoft` | Sign-in with the browser, and an application registered with Entra for IMAP and SMTP. Organizations often forbid it. |
| `manual` | Host, port and `security` (`"tls"` or `"starttls"`) for both `imap` and `smtp`. |

- **The login differs from the address** at many institutions: set `userName`, or change the incoming
  login on the account's page.
- **Sending uses another login or password:** set `smtpUserName` or `smtpAuth`.
- **The server has a certificate of its own authority:** `tls.caFiles = [ "/path/to/ca.pem" ]`. There is no
  way to accept an invalid certificate, or to connect without encryption.
- **Folders have unusual names:** the server usually says which folder is for what. Otherwise name them in
  `folders`.

Another provider that signs in with OAuth needs its details:

```nix
auth = {
  kind = "oauth2";
  provider = "custom";
  clientId = "…";
  authorizationUrl = "https://identity.example.edu/oauth2/authorize";
  tokenUrl = "https://identity.example.edu/oauth2/token";
  scopes = [ "…" ];
  sasl = "xoauth2"; # or oauthbearer
  secretRef = "institution";
};
```

Removing an account disconnects it and leaves its mail on this computer.

### Rules that sort mail

A rule moves mail of an account to a folder as it arrives, or marks it. You need not write one: choose **Sort mail
like this…** in the menu of a message, and Mailstronaut proposes what it has in common with others. In the
configuration, each account has rules of its own:

```nix
accounts = [
  {
    id = "work";
    # …
    rules = [
      {
        conditions = [ { field = "list"; test = "endsWith"; values = [ ".gitlab.example.org" ]; } ];
        moveTo = "GitLab";
      }
      {
        name = "Invoices";
        any = true;
        conditions = [
          { field = "from"; values = [ "billing@" "invoices@" ]; }
          { field = "subject"; test = "startsWith"; values = [ "Invoice" "Facture" ]; }
        ];
        star = true;
      }
    ];
  }
];
```

| Option | Meaning |
| --- | --- |
| `name` | What Settings calls the rule. Without it, its conditions are shown. |
| `conditions` | What has to hold. `field` is `from`, `to` (also Cc), `subject`, `list` (its List-Id), `text` (the body), or the name of any header. `test` is `contains` (if left out), `is`, `startsWith` or `endsWith`. One of the `values` is enough, and capitals make no difference. With `not = true`, none of them may be there. |
| `any` | With `true`, one of the conditions is enough. Without it, all have to hold. |
| `moveTo` | A folder, as Mailstronaut shows its name, or `archive`, `trash` or `junk`. |
| `markRead` | Counts as read, unless it is [meant for you](CLASSIFIER.md#conversations-on-websites-and-lists), such as an answer or a mention, or `attention` is `"always"`. |
| `star` | Gets a star. |
| `attention` | `"always"` or `"never"` needs attention. Without it, [Mailstronaut finds out](CLASSIFIER.md). |

- **The first rule with a `moveTo` that matches is the last one looked at.** Those before it that only mark add up.
- **A message is sorted once**, when it arrives in the inbox. If you move it back, it stays there.
- **Mail that is there already** can be sorted too: the dialog offers it for a new rule, and **Sort the inbox now**
  in the account's settings does it with all rules. For some seconds, **Undo** takes back what they moved.
- **Mailstronaut sorts, not the server.** While it does not run, new mail waits in the inbox.
- **If the folder is gone**, mail stays in the inbox and a notice offers to change the rule.

If Mailstronaut may not write the file, for example because Home Manager does, the dialog copies the rule as
Nix instead of saving it.

### Registering a Google client

Google only lets registered applications read Gmail over IMAP. Once, in the
[Google Auth Platform](https://console.cloud.google.com/auth/overview):

1. **Branding:** name the application. Publishing also asks for a home page and a privacy
   policy; this repository and its [PRIVACY.md](../PRIVACY.md) describe Mailstronaut. Leave the
   logo empty, since a logo starts a verification.
2. **Audience:** External, then **Publish app**. While it stays in Testing, add yourself as a
   test user; Google then ends the sign-in after seven days.
3. **Data Access:** add the scope `https://mail.google.com/`.
4. **Clients:** create a **Desktop app** client and download its JSON file.

Then use **Choose registration file…** on the Add account page, or copy `client_id` and
`client_secret` into `auth.clientId` and `auth.clientSecret`. Google's token endpoint refuses a
desktop client without its secret even with PKCE, although an installed application cannot keep
one: treat it as registration metadata. It ends up readable in the Nix store. It gives nobody access
to mail without your sign-in, but keep it out of public repositories, where someone could pose as
your registration. The sign-in itself stays in the keyring.

## Mail links

The desktop entry offers Mailstronaut for `mailto:` links. To make it the default in Home Manager:

```nix
xdg.mimeApps = {
  enable = true;
  defaultApplications."x-scheme-handler/mailto" = "io.github.eduardz1.Mailstronaut.desktop";
};
```

A link opens a draft in the running window, or starts the application. It can fill in recipients,
subject and text, and nothing else: attachments and other headers in a link are ignored, and
nothing is sent until you press Send.

## Synchronization

Mail is fetched when it arrives, and every `pollSeconds` as well. With `automatic = false`, it is fetched only
with Ctrl+R. All mail is kept on this computer unless `initialDays` sets a limit. Lowering the limit deletes
nothing by itself: **Remove cached mail older than … days**, on the account's page, does. That leaves the mail
on the server, and keeps starred mail, reminders and drafts.

With `background.enabled = true`, closing the window leaves Mailstronaut running, for new mail and
reminders. Ctrl+Q quits. The Flatpak cannot do this yet.

## The local model

There is little to configure. The Nix package and the Flatpak come with a small multilingual
language model, about 460 MB on disk, which finds what needs attention and mail related to a search.
It runs only on this computer's processor, and is in memory only while there is something to read. With a large
mailbox, it asks before it reads all older mail, which can take hours ([SEARCH.md](SEARCH.md)).

`priority.enabled = false` turns the priority group off. To leave the model out, install the smaller
package: wording rules then decide what needs attention, and search finds only the words you type.

```nix
programs.mailstronaut.package =
  inputs.mailstronaut.packages.${pkgs.stdenv.hostPlatform.system}.mailstronaut-without-model;
```

What the model made of your mail is kept in `mailstronaut/meaning` in the XDG data directory. It can
be deleted at any time and is rebuilt from the mail on this computer. See [SEARCH.md](SEARCH.md) and [CLASSIFIER.md](CLASSIFIER.md).

## Spelling

Dictionaries are the Hunspell ones other programs use, found in the `hunspell` folder of the XDG data
directories. Nothing is bundled or downloaded. With Home Manager:

```nix
programs.mailstronaut.dictionaries = with pkgs.hunspellDicts; [ en_GB-ise fr-moderne it_IT ];
```

On NixOS, `environment.systemPackages` works as well. Each paragraph is checked in the language that
knows most of its words, and a paragraph in a language without a dictionary is left alone. When two
variants of a language are in use, such as British and American English, either spelling is right; turn
one off in Settings to insist on the other. Words added with a right click are kept, one a line, in
`words.txt` next to the mail.

## Translation

Mail is translated on this computer, by small models. None comes with the application. Settings has a
list of languages with a button to install each, which downloads its two models, to and from English,
from [Hugging Face](https://huggingface.co/Helsinki-NLP). With Home Manager they can be declared
instead, one direction at a time:

```nix
programs.mailstronaut.translations = [ "fr-en" "en-fr" "en-it" ];
```

Two directions join through English, so the list above also translates French to Italian. A model
takes 300 to 600 MB on disk, and about 1 GB of memory until it has been idle for three minutes.

Both ways install the same files, listed with their hashes in `assets/translations.json`. To add
another of the OPUS-MT models to it: `nix/add-translation.sh sv-en opus-mt-sv-en`. Models installed
from Settings are in `mailstronaut/translation` of the XDG data home, and only those can be removed
there.

A message in another language then has a line above it with a button to translate it (Alt+T), and
the composer has one that translates what you wrote, or what you selected. Nothing is translated
unasked.

## Pictures of people

People stand in the list with their initials. With `pictures.enabled = true`, or the switch in Settings,
the picture they chose for their address stands there instead, if they have one at
[Libravatar](https://www.libravatar.org) or Gravatar. Otherwise the logo of their company does, if it
publishes one in the way of [BIMI](https://bimigroup.org) and has mail refused that others send in
its name.

Libravatar is asked, and asks Gravatar itself, so only one party sees your network address. It is sent
the SHA-256 of each address in the lists you look at. That hides an address it does not know, but not
one it does: it can tell which of its members write to you. Answers are kept next to the mail for a
month, so it does not learn when mail arrives. Turning the switch off deletes them.

A logo is asked for once a month too, wherever the company says it is. That server sees your network
address, but not which mail you have. The domain name server that you use sees the name of the company.

A picture proves nothing about who sent a message, no more than the name beside it.

## Assistants

An assistant that speaks the [Model Context Protocol](https://modelcontextprotocol.io), such as Claude
Code, can search and read your mail and write answers in the composer. Mailstronaut itself contains no
language model for this and contacts no provider. Allow it in Settings, or with
`assistants.enabled = true`, and tell the assistant how to start the server:

```nix
programs.mcp.servers.mailstronaut = { command = "mailstronaut"; args = [ "mcp" ]; };
```

or, without Home Manager, `claude mcp add --scope user mailstronaut -- mailstronaut mcp`. Then ask things
like "what do I need to know about the French tax system, from my mail?" or "answer the latest mail from
the tax office". The answer opens in the composer as an ordinary reply, for you to change and send. "Make
it shorter" changes it there, and Ctrl+Z goes back.

- It can search every folder but Junk and Trash, read conversations, see what needs attention, and read
  and write drafts. It cannot send, move, delete or mark as read: there is no such command.
- It reaches the running application over the session bus, so Mailstronaut has to be open, or running in
  the background. Any program of your desktop session can use that way in while it is allowed.
- **What an assistant reads goes to whoever runs its model.** Only one that runs on this computer keeps
  it here.
- Mail can contain text that tries to give an assistant orders. The assistant is told not to follow it, but
  no such instruction is certain. That is why sending stays with you.
