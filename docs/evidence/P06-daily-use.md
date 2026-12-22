# Using the client for a day's mail

22 December 2026. The app was driven in a private headless Wayland session (sway, no
X server) against a real local Dovecot with two synthetic accounts: newsletters with
inline images, hard-coded white layouts, plain text, `format=flowed`, a thread with
quotes, tables, attachments and requests with deadlines. No real mail was used.

```sh
MAILSTRONAUT_DAILY_GUI_BINARY=target/debug/mailstronaut \
  nix develop .#gui-test --command bash experiments/p02-accounts/credentials.sh
nix develop .#gui-test --command bash experiments/daily/drive.sh 'click 330 400; shot newsletter'
```

`MAILSTRONAUT_DAILY_APPEARANCE`, `_MODE`, `_SCALE` and `_BULK` choose the theme, output
size, scale and the number of extra messages.

## What was wrong, and what happens now

| Found | Now |
| --- | --- |
| The HTML preview flashed while scrolling, resizing and switching | The last finished raster stays until the next is ready, and rasters extend past the visible part. 28 consecutive captures while scrolling down and back show no blank or partial frame. When another message is opened, the previous page stays for at most 250 ms while the new one is prepared; it is inert and never counts as reading. The packaged build took about 110–150 ms, which used to be a blank flash. |
| White emails stayed white in the dark theme | Colors are adapted while painting; photographs and logos are not. A sender's own dark rules still apply. |
| Text and HTML were a choice the reader had to make | Every message is one page in one style. Plain text is under More. |
| Progress bars restarted endlessly for one account | One undownloadable message failed the whole pass, which then began again. It is now set aside and the pass continues; one folder's failure does not stop the others. |
| Routine checks animated the footer | They are silent. Only a long first download shows progress, on one line with a total and Pause. |
| "mail operation changed; refresh before retrying", and an empty list while mail arrived | Grouping computed a moment ago is accepted. Newer mail is grouped next time, and existing conversations stay together. With 4,000 messages arriving, the newest are listed within seconds. |
| Opening a priority message moved its row away | It stays until another message is opened. |

Also walked through: unified inbox and account folders, search and filters, thread
members, compose with a failed send kept in the outbox, archive with Undo, move,
remind me, the row menu, links, attachments, settings; light and dark; 1100, 1440 and
2200 pixels wide, the last at scale 2.

![Dark theme, newsletter](artifacts/p06-daily-use/dark-newsletter.png)

![Light theme, conversation](artifacts/p06-daily-use/light-thread.png)

## Images from the web

Later the same day. The synthetic newsletter's banner was replaced with a real public
picture (`MAILSTRONAUT_DAILY_PICTURE`). It stayed blank until "Load images" was pressed,
then appeared in place in both themes, and the button went away. Its tracking pixel was
neither offered nor loaded. Tests cover what is named, refused and sent.

![Images loaded on request](artifacts/p06-daily-use/loaded-images.png)

## Not established here

- The endless-progress fix is covered by a scripted server which returns a message of
  the wrong size, not by a real iCloud account.
- The older scripts under `experiments/` that click fixed coordinates belong to the
  layout they were recorded with. Their evidence is historical until they are updated.
