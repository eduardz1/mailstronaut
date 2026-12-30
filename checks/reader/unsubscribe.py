"""Leaving a mailing list: one is told who is asked, nobody is asked before that, and what does not
work leads to the other ways a message names."""

from ui import BUTTON, ENTRY, App, Portal, deliver, key, query, say, wait, write

ONCE = ("List-Unsubscribe-Post", "List-Unsubscribe=One-Click")
letter = "News <news@example.test>"
deliver("work", letter, "By mail", "First.", headers=[("List-Unsubscribe", "<mailto:leave-7@lists.example.test?subject=leave>, <https://lists.example.test/leave?u=7>")])
deliver("work", letter, "At once", "Second.", headers=[("List-Unsubscribe", "<https://once.example.test/leave?u=7>, <https://lists.example.test/leave?u=7>"), ONCE])
deliver("work", letter, "Without a way", "Third.")
portal = Portal()


def pages():
    return [request["uri"] for request in portal.requests() if request["method"] == "OpenURI"]


with App() as app:
    app.arrived()
    app.open("Without a way", "Third.")
    assert not app.has("Unsubscribe", BUTTON)
    say("mail that names no way has no button")

    app.open("By mail", "First.")
    app.find("Unsubscribe", BUTTON)
    app.picture("button")
    app.click("Unsubscribe", BUTTON)
    app.find("Message body", ENTRY)
    app.picture("mail")
    write("Goodbye.")
    kept = lambda: query("SELECT CAST(content AS TEXT) FROM drafts")
    wait("a message to the list", lambda: "leave-7@lists.example.test" in str(kept()))
    assert not pages() and not query("SELECT * FROM outbox")
    say("a message to the list is written, and waits to be sent")
    key("ctrl", "1")

    app.open("At once", "Second.")
    app.click("Unsubscribe", BUTTON)
    app.find("Unsubscribe at once.example.test?")
    app.picture("question")
    app.all("Unsubscribe", BUTTON)[-1].click()
    app.find("This did not work. Press Unsubscribe again for another way.")
    app.click("Unsubscribe", BUTTON)
    app.find("Open lists.example.test to unsubscribe?")
    assert not pages()
    app.click("Open page", BUTTON)
    wait("the browser", lambda: pages() == ["https://lists.example.test/leave?u=7"])
    say("what cannot be reached leads to the web page, and that only after a question")
