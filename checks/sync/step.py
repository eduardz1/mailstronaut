"""The application, the server and another mail program stay in step, whatever one of them does
meanwhile: nothing that cannot be done keeps new mail or other changes waiting, and no mail is
missing without a word."""

import time

from between import Line, Other, many
from ui import PLACE, ROW, App, deliver, key, mail, query, say, wait

line = Line()
other = Other(line)
inbox = mail / "work"
KIM = "Kim <kim@example.test>"


def listed(subject):
    return sum(subject in row for row in app.rows())


def arrives(subject):
    """New mail still comes."""
    deliver("work", KIM, subject, "Hi.")
    key("ctrl", "1")
    wait(f"{subject!r} in the list", lambda: key("ctrl", "r") or listed(subject), 25)
    say(subject)


def choose(subject, count):
    """Choose this many rows, which are all that a search finds. Only those in sight have names."""
    app.search(subject)
    wait(f"{subject!r} found", lambda: listed(subject) == len(app.rows()) >= min(count, 12))
    app.all(subject, ROW)[0].click()
    for _ in range(count - 1):
        key("shift", "Down")


def waiting():
    return query("SELECT (SELECT count(*) FROM pending_operations WHERE state!='conflict')+(SELECT count(*) FROM pending_moves)")[0][0]


for name in ["Projects", "Shared", "Old"]:
    other.ask(other.create, name)
many(inbox / ".Projects", "Project note", 2)
many(inbox / ".Shared", "Shared note", 1)
many(inbox, "Offer", 24)
many(inbox, "Withdrawn", 6)

with App() as app:
    app.arrived()

    # A server that is busy says no. That does not mean that the mail is gone.
    refused = []

    def busy(answer, folder):
        if folder == "INBOX" and b" OK " in answer and b"Search completed" in answer:
            refused.append(answer)
            return answer.split()[0] + b" NO [UNAVAILABLE] Try again later.\r\n"
        return b"" if folder == "INBOX" and answer.startswith(b"* SEARCH") else answer

    before = query("SELECT count(*) FROM memberships")
    line.says = busy
    key("ctrl", "r")
    wait("a refused search", lambda: len(refused) > 1)
    assert query("SELECT count(*) FROM memberships") == before
    line.says = lambda answer, folder: answer
    say("a refused search takes no mail away")

    # A folder that is renamed while one looks at it, and one in which nothing may be changed.
    app.click("Toggle work submenu")
    app.click("Shared", PLACE)
    line.says = lambda answer, folder: (
        b"* OK [PERMANENTFLAGS ()] Read-only mailbox.\r\n" if folder == "Shared" and b"PERMANENTFLAGS" in answer else answer
    )
    app.open("Shared note", "Hello.")
    app.click("Projects", PLACE)
    app.open("Project note 0001", "Hello.")
    other.ask(other.rename, "Projects", "Finished")
    arrives("Mail in spite of folders")
    app.find("Finished", PLACE)
    app.gone("Projects", PLACE)

    # The folder one looks at is kept up to date without choosing it again.
    app.click("Finished", PLACE)
    wait("its mail", lambda: listed("Project note") == 2, 20)
    many(inbox / ".Finished", "Later note", 1)
    wait("what is new in it", lambda: key("ctrl", "r") or listed("Later note"), 20)
    say("the open folder is kept up to date")

    # Without a network: more than one batch of marks and moves, a move into a folder and marks
    # on messages which another program takes away meanwhile.
    key("ctrl", "1")
    line.cut()
    app.search("Your weekly report")
    app.open("Your weekly report", "Three alerts")
    app.click("Move to folder")
    app.click("Old")
    choose("Withdrawn", 6)
    key("alt", "s")
    choose("Offer", 24)
    key("alt", "s")
    time.sleep(1)
    key("alt", "e")
    wait("all of it to be kept", lambda: waiting() >= 6 + 24 + 24 + 1)
    other.ask(other.delete, "Old")
    for uid in other.find("INBOX", "Withdrawn"):
        other.ask(other.uid, "STORE", uid, "+FLAGS", "(\\Deleted)")
    other.ask(other.expunge)
    app.search("")
    # The time in which an archived message can be taken back.
    time.sleep(6)
    line.online = True
    arrives("Mail in spite of changes")
    wait("nothing to be left", lambda: key("ctrl", "r") or not waiting(), 30)
    marks = other.marks("Archive", "Offer")
    assert len(marks) == 24 and all("Flagged" in mark for mark in marks), marks
    assert not other.find("INBOX", "Offer") and len(other.find("INBOX", "Your weekly report")) == 1
    wait("the message whose folder is gone", lambda: listed("Your weekly report"))
    say("what was done without a network is done")

    # More mail than is fetched at once, and the end in the middle of it.
    many(inbox, "Batch", 900, "word " * 400)
    batch = "SELECT count(*) FROM messages WHERE subject LIKE 'Batch %'"
    key("ctrl", "r")
    wait("some of it", lambda: query(batch)[0][0] > 300, 30)

with App() as app:
    wait("all of it", lambda: query(batch)[0][0] == 900, 60)
    say("nothing is missing after an interruption")

    # The server counts anew, so that every number is another message.
    line.cut()
    app.search("Iscrizione al corso")
    app.open("Iscrizione al corso", "Gentile")
    key("alt", "e")
    time.sleep(6)
    for index in inbox.glob("dovecot[.-]*"):
        if index.is_file() and "mailbox.log" not in index.name:
            index.unlink()
    app.search("")
    line.online = True
    other = Other(line)
    arrives("Mail in spite of new numbers")
    assert not other.find("Archive", "Iscrizione al corso")
