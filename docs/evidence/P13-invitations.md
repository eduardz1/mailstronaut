# P13 — Invitations (23 December 2026)

An invitation shows the meeting above the message: what, when on the reader's clock, how often, where,
and from whom. Accept, Maybe and Decline send the answer of RFC 5546 to the organiser as a normal mail,
with one part for people and one for their calendar. It goes from the address that was invited.
"Open in calendar" hands the event to the calendar program of the desktop. There is no calendar here.

- `cargo test -p mailstronaut-core --test invitation` covers invitations as Google and Outlook write them:
  time zones under IANA and Windows names, an unknown zone (its own clock is shown, with its name),
  whole days, events without an end, repetition, cancellations, answers to one's own invitations, and
  damaged data. It reads the answer back with an independent parser: only the one who answers is in it,
  with the event, version and zone of the invitation, and nothing of its description. The last answer is
  remembered, and one that was not sent is not.
- In a private native Wayland session with synthetic mail and local IMAP and SMTP servers, an
  invitation was accepted and then declined. Both answers arrived, and the card kept the last one. With
  the SMTP server stopped, the answer waited in the outbox and the invitation stayed unanswered.
  Cancelled, repeated and answered events were looked at in the same session, in light and dark.
  `experiments/daily` has these messages and the server.
  ![An accepted invitation](artifacts/p13-invitations/accepted.png)

Not covered: an answer read by the real Google Calendar or Outlook, and opening the event in a calendar
program through the desktop portal, which the private session does not have. The desktop's own database
recognises the file as `text/calendar`.
