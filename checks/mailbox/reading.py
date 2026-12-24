"""Reading: what counts as having read a message, long lists, long conversations, folders."""

from ui import ROW, App, config, deliver, key, query, run, say, unread, wait, wheel, write

for number in range(1, 41):
    deliver("work", f"Person {number % 3} <p{number % 3}@example.test>", "Long thread", f"Part {number} of it.", 50 - number, f"long-{number}", number > 1 and "long-1")
for number in range(150):
    deliver("home", "Old Friend <friend@example.test>", f"Letter {number:03}", f"The words of letter {number:03}.", 3000 + number)

with App() as app:
    app.arrived()
    wait("all mail", lambda: query("SELECT count(*) FROM messages")[0][0] == 83 + 190)
    before = unread()
    assert "Dinner on Friday?" in before and "Letter 149" in before

    # Going through the list, looking for new mail and coming back from another view open nothing.
    key("ctrl", "l")
    for _ in range(3):
        key("Down")
    key("ctrl", "r")
    app.click("Settings")
    app.find("Theme: Light")
    key("ctrl", "1")
    app.rows()
    assert unread() == before
    say("only going past a message leaves it unread")

    app.open("Dinner on Friday?", "Are you free on Friday evening?")
    before.remove("Dinner on Friday?")
    wait("the opened message to be read", lambda: unread() == before)
    # The message below this one is unread too, whatever else needs attention.
    app.open("Weekly group meeting", "Every Tuesday from now on.")
    before.remove("Weekly group meeting")
    wait("another opened message to be read", lambda: unread() == before)
    key("ctrl", "l")
    key("Down")
    key("Return")
    wait("the next one to be read", lambda: len(unread()) == len(before) - 1)
    before = unread()
    say("a click and Enter open a message, and only that one")

    # A search shows the same mail, and selecting in it opens nothing either.
    key("ctrl", "k")
    write("letter 149")
    app.find("Letter 149", ROW)
    key("ctrl", "l")
    key("Down")
    app.rows()
    assert unread() == before
    key("Return")
    app.page("The words of letter 149.")
    key("ctrl", "k")
    write("nothing-has-this-word", replace=True)
    app.gone("Letter 149", ROW)
    app.click("Clear")
    app.find("Dinner on Friday?", ROW)
    say("search finds old mail, and clearing it brings the inbox back")

    # The list holds a hundred rows at first and fetches more on the way down.
    middle = app.find("Dinner on Friday?", ROW).box
    for _ in range(40):
        if app.has("Letter 148", ROW):
            break
        wheel(middle, 15000)
    app.open("Letter 148", "The words of letter 148.")
    place = app.find("Letter 148", ROW).box
    key("ctrl", "r")
    deliver("home", "Marta Bianchi <marta@example.test>", "Just now", "New.")
    wait("the new message", lambda: "Just now" in unread())
    app.rows()
    top = app.find("Letter 148", ROW).box
    assert top == place, (place, top)
    say("the list goes on past a hundred rows, and new mail does not move it")

    # A long conversation opens at its newest message, with the others a click away.
    key("ctrl", "1")
    key("ctrl", "Home")
    key("ctrl", "k")
    write("long thread")
    app.open("Long thread", "Part 40 of it.")
    app.click("more messages")
    app.find("Part 20 of it.")
    say("a conversation of forty messages opens and unfolds")
    app.click("Clear")

    # The mail of one account, a folder of it, and then the account taken away while it is shown.
    app.click("All mail · Robin Reader · home")
    app.gone("Orbit Weekly", ROW)
    app.open("Rent contract", "Please sign and return")
    app.click("Archive", 91)
    app.gone("Rent contract", ROW)
    config.write_text(config.read_text().replace('[ "work" "home" ]', '[ "work" ]'))
    app.reload()
    app.gone("All mail · Robin Reader · home")
    assert not any("home" in row.split(" · ") for row in app.rows())
    assert query("SELECT count(*) FROM messages WHERE account_id='home'")[0][0] > 150
    say("an account that is taken away disappears, and its mail stays on the disk")

    app.click("Toggle light and dark appearance")
    app.click("Inbox")
    app.open("Orbit Weekly", "The quiet return")
    app.picture("dark")

# Without a server everything is still there.
with App() as app:
    app.open("Orbit Weekly", "The quiet return")
    say("the mail is there after a restart")
