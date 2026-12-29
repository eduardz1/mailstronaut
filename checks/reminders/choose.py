"""Reminders: the ready times, any other time, changing and cancelling, and a restart."""

import calendar
import datetime

from zoneinfo import ZoneInfo

from ui import BUTTON, ROW, App, config, deliver, key, query, say, unread, wait, write

ZONE = ZoneInfo("Europe/Paris")
now = lambda: datetime.datetime.now(ZONE)
tomorrow = now().date() + datetime.timedelta(days=1)


def reminders():
    """What is stored, with the one that was made first at the top."""
    return query("SELECT m.subject, r.due_at, r.time_zone, r.state, r.id, r.generation FROM reminders r JOIN messages m ON m.id=r.message_id ORDER BY instr('Thesis Dinner Réunion', substr(m.subject, 1, 6))")


def at(day, hour, minute, zone=ZONE):
    return int(datetime.datetime.combine(day, datetime.time(hour, minute), zone).timestamp())


def remind(app, choice):
    app.click("Remind", BUTTON)  # "Remind me", or "Reminder set"
    app.click(choice)


def pick(app, shown, day, time):
    """Choose a day and a time in the calendar, which opens at the month of `shown`."""
    app.click("Date and time")
    clock = wait("the calendar", lambda: app.all(role=12))[0]
    left, top, _, height = app.find("Date and time").box
    for _ in range((day.year - shown.year) * 12 + day.month - shown.month):
        app.press(left + 220, top + height + 34)
    # Weeks begin on Sunday. The names of the days are not told to a screen reader.
    cell = (calendar.monthrange(day.year, day.month)[0] + 1) % 7 + day.day - 1
    app.press(left + 28 + 32 * (cell % 7), top + 132 + 32 * (cell // 7))
    if not app.all(role=12):
        app.click("Date and time")
    clock = wait("the time", lambda: app.all(role=12))[0]
    clock.press_left()
    write(time)
    app.picture(f"picked-{time}")
    key("Escape")


with App() as app:
    app.arrived()
    app.open("Doctoral Office", "Please send your thesis")
    wait("it to be read", lambda: "Thesis committee form due soon" not in unread())
    before = unread()
    remind(app, "In one hour")
    wait("a reminder", reminders)
    assert abs(reminders()[0][1] - now().timestamp() - 3600) < 30
    remind(app, "Tomorrow morning")
    wait("tomorrow morning", lambda: reminders()[0][1:4] == (at(tomorrow, 9, 0), "Europe/Paris", "pending"))
    evening = at(now().date(), 18, 0)
    remind(app, "This evening")
    if now().timestamp() < evening:
        wait("this evening", lambda: reminders()[0][1] == evening)
        remind(app, "Tomorrow morning")
        wait("tomorrow morning", lambda: reminders()[0][1] == at(tomorrow, 9, 0))
    else:
        app.rows()
        assert reminders()[0][1] == at(tomorrow, 9, 0)
    say("the ready times are at the right moment, and one that is past is refused")

    remind(app, "Pick a time…")
    app.click("Cancel", BUTTON)
    later = tomorrow + datetime.timedelta(days=1)
    remind(app, "Pick a time…")
    pick(app, tomorrow, later, "1037")
    app.click("Set reminder")
    wait("the chosen time", lambda: reminders()[0][1] == at(later, 10, 37))
    _, _, _, _, identity, generation = reminders()[0]

    app.click("Reminders", 91)
    app.click("Reschedule")
    pick(app, later, later, "1142")
    app.click("Set reminder")
    wait("the changed time", lambda: reminders()[0][1] == at(later, 11, 42))
    assert reminders()[0][4] == identity and reminders()[0][5] > generation and len(reminders()) == 1
    assert unread() == before
    say("any other time can be chosen, and changed from the list")

    # The clocks go forward in the night of the last Sunday of March: 02:30 does not exist.
    year = later.year + (later >= datetime.date(later.year, 3, 24))
    last = datetime.date(year, 3, 31)
    gap = last - datetime.timedelta(days=(last.weekday() + 1) % 7)
    app.click("Reschedule")
    pick(app, later, gap, "0230")
    app.click("Set reminder")
    app.rows()
    app.find("Set reminder")
    assert reminders()[0][1] == at(later, 11, 42)
    pick(app, gap, gap, "0330")
    app.click("Set reminder")
    wait("a time which exists", lambda: reminders()[0][1] == at(gap, 3, 30))
    say("a time that the clocks skip is refused, and can be corrected")

    # Another message begins with its own time, and in the time zone set by then.
    app.click("Inbox")
    app.open("Dinner on Friday?", "Are you free")
    remind(app, "Pick a time…")
    app.click("Set reminder")
    wait("a second reminder", lambda: len(reminders()) == 2)
    assert reminders()[1][:4] == ("Dinner on Friday?", at(tomorrow, 9, 0), "Europe/Paris", "pending")
    config.write_text(config.read_text().replace("Europe/Paris", "UTC"))
    app.reload()
    app.open("Réunion décalée", "Bonjour")
    remind(app, "Tomorrow morning")
    day = datetime.datetime.now(datetime.timezone.utc).date() + datetime.timedelta(days=1)
    wait("a third reminder", lambda: len(reminders()) == 3)
    kept = reminders()
    assert kept[2][1:3] == (at(day, 9, 0, datetime.timezone.utc), "UTC"), kept
    assert kept[1][2] == "Europe/Paris"
    say("each message has its own reminder, and a new time zone leaves the old ones alone")

# More than the list shows at first, and one that is older than all of them.
for number in range(130):
    deliver("work", "News <news@example.test>", f"Old news {number}", "Nothing new.", age=24 * (100 + number))
deliver("work", "Archive <archive@example.test>", "Notes from last winter", "It was cold.", age=24 * 300)

with App() as app:
    app.click("Reminders", 91)
    app.find("Dinner on Friday?")
    assert reminders() == kept
    for left in (2, 1, 0):
        app.click("Remove", BUTTON)
        wait("one less", lambda: sum(row[3] == "pending" for row in reminders()) == left)
    assert query("SELECT (SELECT count(*) FROM drafts) + (SELECT count(*) FROM outbox)") == [(0,)]
    say("reminders survive a restart, and can be cancelled")

    app.click("Inbox")
    wait("the oldest message", lambda: query("SELECT 1 FROM messages WHERE subject='Notes from last winter'"), 30)
    app.search("last winter")
    app.open("Notes from last winter", "It was cold")
    remind(app, "Tomorrow morning")
    wait("its reminder", lambda: any(row[3] == "pending" for row in reminders()))
    app.click("Reminders", 91)
    app.click("Open", BUTTON)
    app.page("It was cold")
    app.find("Notes from last winter", ROW)
    # The keys go on from the chosen row.
    key("Escape")
    app.gone("Back to the list")
    key("Up")
    key("Return")
    app.page("Nothing new")
    wait("the one above it to be read", lambda: "Old news 129" not in unread())
    say("a message opened from its reminder is chosen in the list, however far down it is")
