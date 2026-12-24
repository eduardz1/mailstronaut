"""Search filters: sender and dates, by themselves and with words, in one folder after another."""

from ui import BUTTON, ENTRY, ROW, App, deliver, key, say, unread, wait, write

deliver("work", "Finance Office <old@example.test>", "Old budget review", "Synthetic budget review.", 45 * 24)
deliver("work", "Finance Office <current@example.test>", "Current budget review", "Synthetic budget review.", 1)
deliver("work", "Library <other@example.test>", "Other budget review", "Synthetic budget review.")
KINDS = "Old", "Current", "Other"

with App() as app:
    app.arrived()

    def shown(*kinds):
        """Exactly these of the three reviews are in the list."""
        wait(f"only {kinds}", lambda: tuple(kind for kind in KINDS if app.has(f"{kind} budget review", ROW)) == kinds)

    def sender(words):
        app.click("Search filters", BUTTON)
        app.click("Sender name or address", ENTRY)
        write(words, replace=True)
        app.click("Apply filters")
        key("Escape")
        app.gone("Apply filters")

    before = unread()
    # Written wrong on purpose: a search forgives that.
    app.search("budegt")
    shown(*KINDS)
    app.click("Search filters", BUTTON)
    app.click("Dates")
    app.click("Last 30 days")
    app.click("Apply filters")
    key("Escape")
    app.gone("Apply filters")
    shown("Current", "Other")
    sender("Finance")
    shown("Current")
    say("the sender and the dates narrow a search")

    key("ctrl", "k")
    app.focus("Search mail")
    key("ctrl", "a")
    key("BackSpace")
    shown("Current")
    app.gone("Dinner on Friday?", ROW)
    app.click("Reminders")
    app.click("Inbox")
    shown("Current", "Other")
    say("they work without words, and choosing a place shows all of it")

    # Everything was sent to this address, and nothing came from it.
    sender("work@example.test")
    shown()
    sender("current@example.test")
    shown("Current")
    assert unread() == before
    say("a sender is looked for in names and addresses, and not among those who got it")

    app.open("Current budget review", "Synthetic budget review.")
    wait("the opened message to be read", lambda: unread() == before - {"Current budget review"})
    app.click("Search filters", BUTTON)
    app.click("Clear filters")
    key("Escape")
    shown("Current", "Other")
    app.find("Dinner on Friday?", ROW)
    say("only the opened message was read, and clearing the filters brings the rest back")
