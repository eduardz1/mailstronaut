"""A mailbox that is in use or damaged: the window says so, and goes on once that is repaired."""

import fcntl

from ui import App, database, query, say, unread, wait

with App() as app:
    app.arrived()
    app.open("Dinner on Friday?", "Are you free on Friday evening?")
    wait("it to be read", lambda: "Dinner on Friday?" not in unread())
    count = query("SELECT count(*) FROM messages")[0][0]
profile = database.parent

with (profile / "profile.lock").open("r+") as lock:
    fcntl.flock(lock, fcntl.LOCK_EX)
    with App() as app:
        app.find("Retry opening local mail")
        app.picture("in-use")
        fcntl.flock(lock, fcntl.LOCK_UN)
        app.click("Retry opening local mail")
        app.open("Réunion décalée", "Bonjour")
        assert profile.stat().st_mode & 0o777 == 0o700 and database.stat().st_mode & 0o777 == 0o600
        say("a mailbox in use opens in the same window once it is free")

healthy = profile.with_name("healthy")
profile.rename(healthy)
profile.mkdir(mode=0o700)
database.write_text("not a database")
with App() as app:
    app.find("Retry opening local mail")
    app.picture("damaged")
    app.click("Retry opening local mail")
    app.find("Retry opening local mail")
    assert database.read_text() == "not a database"
    profile.rename(profile.with_name("damaged"))
    healthy.rename(profile)
    app.click("Retry opening local mail")
    app.open("Dinner on Friday?", "Are you free on Friday evening?")
    assert query("SELECT count(*) FROM messages")[0][0] == count
    say("a damaged mailbox is left as it is, and the good one opens when it is put back")
