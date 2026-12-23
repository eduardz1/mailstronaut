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
