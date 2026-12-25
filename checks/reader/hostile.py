"""Mail made to deceive or to do harm: who it is from, where its links lead, files that are not
what they seem, and pages that take forever."""

import time

from ui import BUTTON, ROW, App, Portal, colour, deliver, mail, pointer, say, wait

GREEN = "<style>body{margin:0}a{display:block;height:20px}</style><div style='background:#33aa66;height:20px'></div>"
ADA = "Ada <ada@example.test>"
deliver(
    "work",
    ADA,
    "Links here",
    "words",
    html=GREEN
    + "<a href='https://good.example.test/'>words</a><a href='https://thief.test/'>https://bank.example.test/login</a>",
)
deliver("work", '"service@bank.example.test" <eve@thief.test>', "Who is it", "Some words.")
deliver("work", '"' + "Bank " * 200 + '" <eve@thief.test>', "Long name", "Other words.")
deliver("work", ADA, "Turned name", "Look at this.", files=[("invoice\u202efdp.exe", b"MZ")])
deliver("work", ADA, "Broken file", "It broke.", files=[("broken.pdf", b"%PDF-1.4 and more words")])
[broken] = [path for path in (mail / "work" / "new").iterdir() if b"broken.pdf" in path.read_bytes()]
broken.write_bytes(broken.read_bytes().replace(b"JVBERi0x", b"JVBE!!!!Ri0x"))
deliver("work", ADA, "Endless words", "The beginning. " + "more words " * 300_000)
deliver("work", ADA, "Slow page", "slow", html="<div " + " ".join(f"a{n}=b" for n in range(200_000)) + ">x</div>")
deliver("work", ADA, "Ordinary one", "ordinary", html=GREEN + "<p>Quite ordinary.</p>")


def green():
    return wait("the page", lambda: colour(51, 170, 102))


with App() as app:
    app.arrived()
    portal = Portal()
    (portal.folder / "chooser-answer").write_text("file:///opened")

    def opened():
        return [request["uri"] for request in portal.requests() if request["method"] == "OpenURI"]

    app.click("Links here", ROW)
    left, top, *_ = green()
    pointer("set", left + 10, top + 30)
    app.find("https://good.example.test/")
    app.press(left + 10, top + 30)
    wait("the browser", lambda: opened() == ["https://good.example.test/"])
    # The desktop takes a moment to say that it opened the link.
    time.sleep(1.5)
    app.press(left + 10, top + 50)
    app.find("This link leads somewhere else")
    time.sleep(0.6)  # until it has faded in
    app.picture("link")
    app.find("https://thief.test/")
    app.click("Cancel", BUTTON)
    time.sleep(0.5)
    assert len(opened()) == 1
    app.gone("Open anyway")
    app.press(left + 10, top + 50)
    app.click("Open anyway", BUTTON)
    wait("the browser", lambda: opened()[1:] == ["https://thief.test/"])
    say("a link says where it leads, and asks when its words name another place")

    assert app.find("Who is it", ROW).name.startswith("eve@thief.test"), app.rows()
    app.open("Long name", "Other words.")
    [left, _, wide, _] = wait("the address", lambda: [b for n in app.all("eve@thief.test") if (b := n.box)[0] > 610])[0]
    app.picture("name")
    assert left > 700 and wide > 80 and left + wide < 1300, (left, wide)
    say("a name does not pass for an address, or push it out of sight")

    app.open("Turned name", "Look at this.")
    app.find("Save invoicefdp.exe", BUTTON)
    app.open("Broken file", "It broke.")
    target = portal.folder / "broken.pdf"
    portal.choose(target, lambda: app.click("Save broken.pdf", BUTTON))
    app.find("Attachment saved. It was damaged")
    assert target.read_bytes().startswith(b"%PDF"), target.read_bytes()
    say("files have their real ending, and a damaged one is saved as far as it goes")

    app.open("Endless words", "The beginning.")
    app.find("This message is very long")
    app.click("Slow page", ROW)
    time.sleep(2)
    began = time.monotonic()
    app.click("Ordinary one", ROW)
    green()
    assert time.monotonic() - began < 6, "a page held up the next one"
    say("a page that takes forever does not hold up the next message")
