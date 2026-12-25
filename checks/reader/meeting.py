"""An invitation whose event is cancelled or moved by a message that comes later."""

import datetime

from ui import BUTTON, ROW, App, deliver, say

ADA = "Ada <ada@example.test>"
# What the answers are to a screen reader.
SWITCH = 62
SOON = datetime.datetime.now(datetime.UTC) + datetime.timedelta(days=9)


def event(method, sequence, days=0):
    day = SOON + datetime.timedelta(days=days)
    lines = f"""BEGIN:VCALENDAR
VERSION:2.0
PRODID:-//Synthetic//EN
METHOD:{method}
BEGIN:VEVENT
UID:telescope-1
DTSTAMP:{SOON:%Y%m%d}T080000Z
ORGANIZER;CN=Ada:mailto:ada@example.test
ATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:work@example.test
SUMMARY:Telescope time
DTSTART:{day:%Y%m%d}T130000Z
DTEND:{day:%Y%m%d}T140000Z
SEQUENCE:{sequence}
END:VEVENT
END:VCALENDAR
"""
    return [("invite.ics", lines.replace("\n", "\r\n").encode())]


deliver("work", ADA, "First plan", "Please come.", age=3, files=event("REQUEST", 0))
with App() as app:
    app.arrived()
    app.click("First plan", ROW)
    app.find("Maybe", SWITCH)
    app.find("Open in calendar", BUTTON)
    assert not app.has("A later message")

    deliver("work", ADA, "Another day", "It has to be later.", age=2, files=event("REQUEST", 1, days=1))
    app.click("Another day", ROW)
    app.find("It has to be later.")
    app.find("Maybe", SWITCH)
    app.click("First plan", ROW)
    app.find("A later message changes this.")
    app.gone("Maybe", SWITCH)
    say("an invitation that was changed later is not answered any more")

    # As many calendars do it, without a new version.
    deliver("work", ADA, "No meeting", "It is off.", age=1, files=event("CANCEL", 1, days=1))
    app.click("No meeting", ROW)
    app.find("Cancelled by Ada")
    for subject in ("Another day", "First plan"):
        app.click(subject, ROW)
        app.find("A later message cancels this.")
        app.gone("Maybe", SWITCH)
        app.gone("Open in calendar", BUTTON)
    app.picture("cancelled")
    say("an invitation that was cancelled later says so and does not offer an answer")
