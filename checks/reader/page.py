"""How a message page is shown: what it may not reach, its links, copying, size and colours."""

import http.server
import pathlib
import threading
import time

from ui import BUTTON, ROW, App, Portal, colour, copied, deliver, folder, key, pointer, query, run, say, settings, wait, write

GREEN, BLUE, TAIL, YELLOW, PINK, DARK, NIGHT = (51, 170, 102), (51, 85, 170), (0, 255, 255), (221, 221, 102), (204, 136, 170), (32, 36, 43), (0, 90, 44)
STRIPES = (255, 0, 0), (0, 255, 0), (0, 0, 255)
picture = pathlib.Path("assets/inline-fixture.png").read_bytes()
secret = folder / "a file of the reader.png"
secret.write_bytes(picture)

asked = []


class Tracker(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        asked.append(self.path)
        self.send_response(200)
        self.end_headers()

    log_message = lambda *_: None


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Tracker)
threading.Thread(target=server.serve_forever, daemon=True).start()
web = f"http://127.0.0.1:{server.server_port}"

deliver("work", "Alpha <alpha@example.test>", "Page alpha", "Plain words of alpha.", 0.1, pictures=[("shared", picture)], html=f"""
<style>@import url('{web}/style');
@font-face {{ font-family: far; src: url('{secret.as_uri()}') }}
body {{ margin: 0; background: #fff; color: #18202a; font: 16px sans-serif }}
.top {{ height: 80px; padding-left: 20px; background: #33aa66 }} .far {{ font-family: far; background-image: url('{web}/background') }}
@media (max-width: 700px) {{ .top {{ background: #3355aa }} }}
@media (prefers-color-scheme: dark) {{ body {{ background: #20242b; color: #edf1fa }} }}</style>
<div class="top">Heading of alpha · Bonjour · 世界</div><img src="cid:shared" width="96" height="32">
<p><a href="{web}/activate" style="color:#456789;background:#ffee00">Open the made-up link</a></p>
<p class="far">Words beside what is refused.</p><img src="{web}/tracking"><img src="{secret.as_uri()}">
<img src="https://localhost:{server.server_port}/picture" width="40" height="40">
<iframe src="{web}/frame"></iframe><script>fetch('{web}/script')</script>
<div style="height: 1600px">A long message.</div><div style="height: 80px; background: #00ffff">The end of alpha</div>""")
deliver("work", "Beta <beta@example.test>", "Page beta", "Plain words of beta.", 0.2, html="""<style>body { margin: 0 }</style>
<div style="height: 100px; background: #dddd66">Heading of beta</div><img src="cid:shared" width="96" height="32"><p>Beta has no picture.</p>""")
deliver("work", "Gamma <gamma@example.test>", "Page gamma", "Plain words of gamma.", 0.3, pictures=[("shared", b"not a picture")], html="""
<style>body { margin: 0 }</style><div style="height: 100px; background: #cc88aa">Heading of gamma</div><img src="cid:shared" width="96" height="32">""")
deliver("work", "Delta <delta@example.test>", "Page delta", "Only plain words in delta.", 0.4)

trace = folder / "trace"
watch = ["strace", "--kill-on-exit", "-ff", "-s", "1024", "-e", "trace=%network,%file", "-o", trace]


def show(name, rgb):
    """Open a message by its row, and give the place of its heading once that is painted."""
    app.click(f"Page {name}", ROW)
    return wait(f"the page of {name}", lambda: colour(*rgb))


def copy_heading(rgb, scale=1):
    """Draw over the heading with the pointer, and copy it."""
    left, top, width, _ = (side // scale for side in wait("the heading", lambda: colour(*rgb)))
    pointer("set", left + 21, top + 9)
    pointer("press", "button1")
    # Sway moves its own pointer only after the button is up again.
    run("wlrctl", "pointer", "move", min(width - 24, 340), 0)
    pointer("release", "button1")
    time.sleep(0.2)
    run("wl-copy", "something else")
    key("ctrl", "c")
    wait("the heading to be copied", lambda: copied() == "Heading of alpha · Bonjour · 世界")


def stripes():
    """The picture's three colours, 32 pixels each, whose edges run into each other a little."""
    return [colour(*rgb) for rgb in STRIPES]


def steps(found, size):
    return all(abs(after[0] - before[0] - size) <= size / 8 for before, after in zip(found, found[1:]))


with App(watch) as app:
    portal = Portal()
    app.arrived()
    left, top, width, height = show("alpha", GREEN)
    assert height == 80 and width > 500, (width, height)
    red, green, blue = wait("the picture in the message", lambda: all(stripes()) and stripes())
    assert red[1] == green[1] == blue[1] and red[3] == 32 and steps([red, green, blue], 32), (red, green, blue)
    app.picture("light")
    say("a message shows its own picture where it belongs")

    copy_heading(GREEN)
    link = colour(255, 238, 0)
    link = link[0] + 20, link[1] + 4
    asked_for = portal.choose(secret, lambda: app.press(*link))
    assert (asked_for["method"], asked_for["uri"]) == ("OpenURI", f"{web}/activate"), asked_for
    # The button of the links rests until the desktop has taken the one before.
    wait("the keyboard on the links", lambda: key("ctrl", "shift", "l") or "Links in this message" in app.focused())
    key("Return")
    app.find(f"{web}/activate")
    key("Down")
    portal.choose("cancel", lambda: key("Return"))
    app.find("Opening the link was cancelled")
    say("text is copied as it was written, and a link opens in the browser by pointer or keys")

    # Pages turn by key, once the message has the keyboard.
    app.press(left + 300, top + 60)
    key("End")
    wait("the end of the message", lambda: colour(*TAIL) and not colour(*GREEN))
    key("Home")
    wait("its beginning", lambda: colour(*GREEN) and not colour(*TAIL))
    say("Home and End go to the ends of the message")

    run("swaymsg", "output", "HEADLESS-1", "mode", "1000x900")
    wait("the page for a narrow window", lambda: colour(*BLUE) and not colour(*GREEN))
    copy_heading(BLUE)
    run("swaymsg", "output", "HEADLESS-1", "mode", "2880x1800", "scale", "2")
    wait("the page in twice the size", lambda: (colour(*GREEN) or (0,) * 4)[3] == 160 and all(stripes()))
    assert steps(stripes(), 64), stripes()
    copy_heading(GREEN, 2)
    app.picture("large")
    run("swaymsg", "output", "HEADLESS-1", "mode", "1440x900", "scale", "1")
    wait("the page in its first size", lambda: (colour(*GREEN) or (0,) * 4)[3] == 80)
    say("the page follows the width of the window and the scale of the screen")

    app.click("Toggle light and dark appearance")
    # The page keeps its own dark colours, and what it left bright is darkened with its hue.
    wait("the dark page", lambda: colour(*DARK) and colour(*NIGHT) and not colour(*GREEN))
    copy_heading(NIGHT)
    app.picture("dark")
    app.click("Toggle light and dark appearance")
    say("a message with dark colours of its own shows them")

    # The other messages name the same picture without having it.
    show("beta", YELLOW)
    assert not any(stripes()) and not colour(*GREEN)
    show("gamma", PINK)
    assert not any(stripes())
    for _ in range(8):
        app.click("Page alpha", ROW)
        app.click("Page beta", ROW)
    wait("the last of them", lambda: colour(*YELLOW))
    time.sleep(1)
    assert colour(*YELLOW) and not any(stripes()) and not colour(*GREEN)
    app.click("Settings")
    app.find("Theme: Light")
    key("ctrl", "1")
    wait("the message again", lambda: colour(*YELLOW))
    app.click("Page delta", ROW)
    app.page("Only plain words in delta.")
    # The page before may stand in for a quarter of a second.
    wait("nothing of the message before", lambda: not colour(*YELLOW), 2)
    say("no message shows a part of another one")

    # Light words on a picture that is left out have something dark behind them.
    sky = f"<div style='background:url({web}/sky) center/cover;padding:40px'><h1 style='color:#fff'>Sale</h1></div>"
    deliver("work", "Epsilon <epsilon@example.test>", "Page epsilon", "Plain words of epsilon.", html=sky)
    app.click("Page epsilon", ROW)
    app.page("Plain words of epsilon.")
    wait("a surface in place of the picture", lambda: colour(75, 83, 98))
    app.find("Load images", BUTTON)
    app.picture("behind")
    say("words on a picture that is left out stay readable")

    # Asked for its pictures, the application still leaves this computer and its network alone.
    show("alpha", GREEN)
    app.click("Load images", BUTTON)
    app.find("Load images", BUTTON)
    app.picture("images")

    # A sender can be allowed for good. Then its images are asked for when a message is opened.
    app.click("More choices for images", BUTTON)
    app.picture("choices")
    assert not app.has(", in all mail"), "an address without a name cannot be allowed"
    app.click("In all mail from alpha@example.test")
    wait("the sender to be allowed", lambda: query("SELECT source FROM image_sources") == [("alpha@example.test",)])
    # Nothing arrived, so they are still offered.
    app.click("More choices for images", BUTTON)
    app.find("Allowed senders and websites…")
    assert not app.has("In all mail from") and not app.has("Always load images"), "nothing is left to allow"
    app.click("Allowed senders and websites…")
    app.click("Remove alpha@example.test", BUTTON)
    app.find("No sender or website is allowed yet.")
    wait("nobody to be allowed", lambda: not query("SELECT source FROM image_sources"))
    say("a sender is allowed from the menu, and no longer from Settings")

server.shutdown()
calls = "\n".join(path.read_text() for path in folder.glob("trace.*"))
# Port 0 is how the system asks itself which address would be used. Nothing is sent.
ports = {0} | {account[side]["port"] for account in settings()["accounts"] for side in ("imap", "smtp")}
reached = {line for line in calls.splitlines() if "connect(" in line and "sin" in line and "AF_UNIX" not in line}
assert any("connect(" in line for line in reached), "the mail server should have been seen"
strange = [line for line in reached if not any(f"htons({port})" in line for port in ports)]
assert not strange, strange
assert "config.nix" in calls and str(secret) not in calls
assert asked == [], asked
say("a message reaches nothing: no address but the mail server, and no file")
