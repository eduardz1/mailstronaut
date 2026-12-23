# Privacy policy

Mailstronaut is a desktop email client. It runs on your computer and has no
server of its own. Its developers never receive your mail, your addresses, your
credentials or any usage data.

## What it stores, and where

- **Mail and settings:** messages, attachments, drafts, reminders and the search
  index are kept in your user data directory on your computer. They are readable
  only by your user account but are not encrypted by Mailstronaut; use disk
  encryption if you need that.
- **Credentials:** passwords and sign-in tokens are kept in your desktop's
  encrypted keyring. They are never written to configuration files or logs.

## What it connects to

- The mail servers of the accounts you add, to receive, organize and send mail.
- The sign-in service of an account that uses one, such as Google or Microsoft.
- The web servers holding a message's remote images, only when you ask for that
  message's images to be loaded.
- [Libravatar](https://www.libravatar.org), only if you turn on pictures of people. It is sent a hash of
  the addresses in the lists you look at, from which it can tell those it knows. With the same switch,
  the servers where companies that write to you keep their logo; they are sent nothing.
- [Hugging Face](https://huggingface.co), only when you install a language for translation in Settings.

There is no telemetry, advertising, crash reporting or analytics. Links open in
your web browser, which has its own policy.

## Language models

Priority, search by meaning and translation run on your computer. Mailstronaut
does not send your mail to any AI service, and does not use it to train models.

You can allow an assistant that runs on your computer, such as Claude Code, to
search and read your mail. This is off unless you turn it on. What such an
assistant reads goes to whoever runs its model, under their policy.

## Google accounts

With your consent, Mailstronaut uses the `https://mail.google.com/` permission to
read, organize and send your Gmail messages at your request. That data goes only
between your computer and Google. It is not sold, shared with third parties, used
for advertising, or read by any person other than you.

Mailstronaut's use and transfer of information received from Google APIs adheres
to the [Google API Services User Data Policy](https://developers.google.com/terms/api-services-user-data-policy),
including the Limited Use requirements.

You can withdraw access at any time in your
[Google Account](https://myaccount.google.com/connections).

## Deleting your data

Deleting Mailstronaut's data directory removes the local copy of your mail, and
your desktop's keyring manager can delete its saved credentials. Neither affects
the mail on your provider's server.

## Questions

Open an issue at <https://github.com/eduardz1/mailstronaut/issues>. Changes to
this policy are recorded in this file's history.
