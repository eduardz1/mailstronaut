"""Nothing one writes is lost or goes out in another name: with a sender chosen late, typing without
a pause, a window closed right after Send, and a second message that was refused."""

import email
import signal
import time

from ui import BUTTON, App, config, folder, key, query, run, say, wait, write

outgoing = folder / "outgoing"
far = folder / "far"
taken = set()


def compose(to, subject, text):
    key("ctrl", "n")
    for name, words in [("To recipients", to + ", "), ("Subject", subject), ("Message body", text)]:
        app.focus(name)
        write(words)
        time.sleep(0.3)
        if name != "Message body":
            key("Tab")


def sent(seconds=15):
    """The next message at the server."""
    new = wait("a message at the server", lambda: {*outgoing.iterdir()} - taken, seconds)
    taken.update(new)
    time.sleep(0.2)
    return email.message_from_bytes(new.pop().read_bytes(), policy=email.policy.default)


def drafts():
    return query("SELECT json_extract(CAST(content AS TEXT),'$.subject') FROM drafts WHERE closed=0")


def close():
    run("swaymsg", '[app_id="io.github.eduardz1.Mailstronaut"] kill')


text = config.read_text()
text = text.replace("inherit id;", 'inherit id; signature = "Robin at ${id}";')
config.write_text(text)

with App() as app:
    app.arrived()
    compose("ada@elsewhere.test", "Changed", "Hello Ada.")
    app.find("Saved locally")
    app.click("Sending identity")
    app.click("home@example.test")
    time.sleep(1)
    key("ctrl", "Return")
    message = sent()
    assert "home@example.test" in message["From"] and "Robin at home" in message.get_content(), message.as_string()
    assert "Robin at work" not in message.get_content()
    say("a message goes out in the name that is chosen")
    app.gone("Message body")

    app.open("Seminars", "Dear colleagues")
    key("alt", "r")
    app.click("Write on a full page")
    app.click("Sending identity")
    app.click("home@example.test")
    time.sleep(1)
    app.focus("Message body")
    write("Good.")
    key("ctrl", "Return")
    message = sent()
    assert "home@example.test" in message["From"] and message["Subject"].startswith("Re: Seminar"), message.as_string()
    assert "Dear colleagues" in message.get_body(("plain",)).get_content(), message.as_string()
    say("an answer in another name is still an answer")
    app.gone("Message body")
    key("Escape")

    for number in (1, 2):
        compose("refused@elsewhere.test", f"Refused {number}", "Hello.")
        key("ctrl", "Return")
        wait("the refusal", lambda: len(query("SELECT 1 FROM outbox WHERE phase='failed'")) == number)
        app.gone("Message body")
    key("ctrl", "2")
    assert len(app.all("Retry", BUTTON)) == 2 and app.has("Refused 1") and app.has("Refused 2")
    say("each message that was refused has a name")

    key("ctrl", "n")
    app.focus("To recipients")
    write("kim@elsewhere.test, ")
    key("Tab")
    app.focus("Subject")
    begun = time.monotonic()
    words = 0
    while time.monotonic() - begun < 8:
        run("wtype", "-d", "30", "--", f"word{words} ")
        words += 1
    app.process.send_signal(signal.SIGKILL)
    app.ended = True
    kept = max((subject for (subject,) in drafts()), key=len)
    assert f"word{words // 2}" in kept, (words, kept)
    say(f"of {words} words typed without a pause, {kept.count('word')} were kept")

far.touch()
for background in (False, True):
    if background:
        config.write_text(text.replace("schemaVersion = 1;", "schemaVersion = 1; background.enabled = true;"))
    for after in (0.1, 0.6, 1.2):
        with App() as app:
            app.find("Updated", seconds=30)
            compose("ada@elsewhere.test", f"Closed after {after}", "Hello.")
            key("ctrl", "Return")
            time.sleep(after)
            close()
            assert sent()["Subject"] == f"Closed after {after}"
            wait("its record", lambda: query("SELECT phase FROM outbox ORDER BY rowid DESC LIMIT 1") == [("accepted",)])
            if background:
                assert app.process.poll() is None
                app.process.terminate()
            else:
                assert app.process.wait(timeout=10) == 0
            app.ended = True
    say("a message goes out although the window is closed" + (", with work in the background" if background else ""))
