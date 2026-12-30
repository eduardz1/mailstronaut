"""Use the application as a person does, finding everything by the name a screen reader says.

A check imports this and is run by checks/run.sh inside checks/daily/session.sh: two made-up
accounts on a real mail server, and a private desktop. As a screen reader is on all the time, two
parts of the window which claim the same identity stop a debug build, and with it the check.
"""

import atexit
import email.message
import email.policy
import email.utils
import json
import os
import pathlib
import sqlite3
import subprocess
import time

from jeepney import DBusAddress, MessageType, new_method_call
from jeepney.io.blocking import open_dbus_connection

folder = pathlib.Path(os.environ["artifacts"])
config = pathlib.Path(os.environ["config"])
# Only where there is a mail server.
mail = pathlib.Path(os.environ.get("dovecot_root", "none")) / "mail"
database = pathlib.Path(os.environ["XDG_DATA_HOME"]) / "mailstronaut/mail.sqlite3"
BUTTON, ENTRY, ROW, PAGE, NOTE, ITEM, NUMBER, PLACE, SWITCH = 43, 79, 32, 82, 97, 35, 52, 91, 62
FOCUSED = 1 << 12


def run(*command, **options):
    return subprocess.run(list(map(str, command)), check=True, stdout=subprocess.PIPE, text=True, **options).stdout


def wait(what, condition, seconds=10):
    """The first true answer of `condition`; a check fails if there is none in time."""
    end = time.monotonic() + seconds
    while True:
        answer = condition()
        if answer:
            return answer
        assert time.monotonic() < end, f"waited {seconds} s: {what}"
        time.sleep(0.1)


def say(what):
    print("OK:", what, flush=True)


def query(sql, *values):
    """What the application has stored, as it says itself to other readers of the file."""
    with sqlite3.connect(f"file:{database}?mode=ro", uri=True) as store:
        return store.execute(sql, values).fetchall()


def unread():
    """The subjects of all mail not read, with what still waits for the server taken into account."""
    rows = query("SELECT subject FROM messages m JOIN effective_memberships s ON s.message_id=m.id GROUP BY m.id HAVING min(seen)=0")
    return {subject for (subject,) in rows}


def deliver(box, sender, subject, text, age=0, mid=None, answers=None, html=None, files=(), pictures=(), headers=()):
    """A new message on the server, `age` hours old."""
    message = email.message.EmailMessage(policy=email.policy.SMTP)
    when = time.time() - age * 3600
    deliver.count += 1
    mid = mid or f"delivered-{deliver.count}"
    message["From"], message["To"], message["Subject"] = sender, f"{box}@example.test", subject
    message["Date"], message["Message-ID"] = email.utils.formatdate(when), f"<{mid}>" if "@" in mid else f"<{mid}@example.test>"
    for name, value in headers:
        message[name] = value
    if answers:
        message["References"] = message["In-Reply-To"] = f"<{answers}@example.test>"
    message.set_content(text)
    if html:
        message.add_alternative(html, subtype="html")
        for name, picture in pictures:
            message.get_payload()[-1].add_related(picture, "image", "png", cid=f"<{name}>", disposition="inline")
    for name, content in files:
        message.add_attachment(content, maintype="application", subtype="octet-stream", filename=name)
    path = mail / box / "tmp" / f"{int(when)}.{deliver.count}.check"
    path.write_bytes(message.as_bytes())
    os.utime(path, (when, when))
    path.rename(mail / box / "new" / path.name)


deliver.count = 0


def key(*keys):
    """Press a key with others held: key("ctrl", "k")."""
    *held, last = keys
    down = [word for name in held for word in ("-M", name)]
    up = [word for name in reversed(held) for word in ("-m", name)]
    run("wtype", *down, "-k", last, *up)
    time.sleep(0.15)


def write(text, replace=False):
    if replace:
        key("ctrl", "a")
    run("wtype", "-d", "4", "--", text)
    time.sleep(0.15)


def pointer(*what):
    run("swaymsg", "seat", "seat0", "cursor", *what)


def wheel(box, pixels):
    """Turn the wheel over a place in the window: down, or up when negative."""
    left, top, width, height = box
    pointer("set", left + width // 2, top + 30)
    run("wlrctl", "pointer", "scroll", pixels, 0)
    time.sleep(0.2)


def settings(source=None):
    """The configuration as the application understands it."""
    text = (source or config).read_text()
    return json.loads(run(os.environ["APP"], "--internal-evaluate-config", input=text))["Success"]


def screen():
    """Width, height and the pixels of the whole screen, three bytes each."""
    _, size, _, pixels = subprocess.run(["grim", "-t", "ppm", "-"], check=True, capture_output=True, timeout=15).stdout.split(b"\n", 3)
    return *map(int, size.split()), pixels


def colour(*rgb):
    """Where the screen shows exactly this colour: left, top, width and height, or None."""
    width, height, pixels = screen()
    # One byte for each point: whether all three of its parts are as asked.
    same = (int.from_bytes(pixels[part::3].translate(bytes(value == wanted for value in range(256)))) for part, wanted in enumerate(rgb))
    points = (next(same) & next(same) & next(same)).to_bytes(width * height)
    rows = {row: line for row in range(height) if bytes([1] * 6) in (line := points[row * width : (row + 1) * width])}
    if not rows:
        return None
    left = min(line.find(bytes([1] * 6)) for line in rows.values())
    right = max(line.rfind(bytes([1] * 6)) + 6 for line in rows.values())
    return left, min(rows), right - left, max(rows) + 1 - min(rows)


def copied():
    return run("wl-paste", "--no-newline", timeout=5)


class Portal:
    """What a desktop offers to programs: here, a file chooser which answers what it is told, a
    browser which only notes the address, and a key for the passwords of a sandbox."""

    state = None

    def __init__(self):
        # There can be only one, and a sandbox needs it from the start.
        self.__dict__ = Portal.state or self.start()

    def start(self):
        self.folder = pathlib.Path(os.environ["MAILSTRONAUT_SECRET_TEST_ROOT"]) / "portal"
        self.folder.mkdir()
        (self.folder / "portal-secret").write_text("SYNTHETIC-PORTAL-SECRET-NOT-REAL-" + "0123456789" * 4)
        environment = {**os.environ, "MAILSTRONAUT_PORTAL_ROOT": str(self.folder)}
        command = [os.environ["APP_TESTS"], "portal_fixture::serve_portals", "--ignored", "--exact"]
        self.process = subprocess.Popen(command, env=environment, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        atexit.register(self.process.kill)
        wait("the file chooser", (self.folder / "portal-ready").exists)
        Portal.state = self.__dict__
        return self.__dict__

    def requests(self):
        asked = self.folder / "chooser-requests.jsonl"
        return [json.loads(line) for line in asked.read_text().splitlines()] if asked.exists() else []

    def choose(self, answer, click):
        """Answer the next question with "cancel", "deny" or a file, and wait until it was asked."""
        before = len(self.requests())
        (self.folder / "chooser-answer").write_text(answer.as_uri() if isinstance(answer, pathlib.Path) else answer)
        click()
        # A large file is fetched before its question comes.
        wait("the desktop to be asked", lambda: len(self.requests()) > before, 20)
        return self.requests()[-1]


class Bus:
    """Questions to one message bus, many at a time."""

    def __init__(self, address):
        own, os.environ["DBUS_SESSION_BUS_ADDRESS"] = os.environ["DBUS_SESSION_BUS_ADDRESS"], address
        self.connection = open_dbus_connection("SESSION")
        os.environ["DBUS_SESSION_BUS_ADDRESS"] = own

    def ask(self, questions):
        serials = []
        for (name, path), interface, method, signature, body in questions:
            message = new_method_call(DBusAddress(path, name, interface), method, signature, body)
            serials.append(next(self.connection.outgoing_serial))
            self.connection.send(message, serial=serials[-1])
        answers, end = {}, time.monotonic() + 10
        while len(answers) < len(serials):
            message = self.connection.receive(timeout=max(0.01, end - time.monotonic()))
            fields = {field.name: value for field, value in message.header.fields.items()}
            if message.header.message_type in (MessageType.method_return, MessageType.error):
                failed = message.header.message_type == MessageType.error
                answers[fields["reply_serial"]] = None if failed else message.body
        return [answers[serial] for serial in serials]


class Node:
    def __init__(self, app, place, name, role, states):
        self.app, self.place, self.name, self.role, self.states = app, place, name, role, states

    focused = property(lambda self: bool(self.states & FOCUSED))

    @property
    def box(self):
        """Left, top, width and height. The window fills the screen."""
        answer = self.app.bus.ask([(self.place, "org.a11y.atspi.Component", "GetExtents", "u", (1,))])[0]
        return answer[0] if answer else (0, 0, 0, 0)

    @property
    def text(self):
        return self.app.bus.ask([(self.place, "org.a11y.atspi.Text", "GetText", "ii", (0, -1))])[0][0]

    def click(self, button="button1"):
        left, top, width, height = self.box
        assert width and height, f"{self.name!r} is not on the screen"
        self.app.press(left + width // 2, top + height // 2, button)

    def press_left(self):
        """Click the first of the numbers which make up a time."""
        left, top, _, height = self.box
        self.app.press(left + 14, top + height // 2)


class App:
    """The running application. `with App() as app:` closes it as a desktop does, and looks for
    trouble in what it wrote."""

    count = 0
    # Set by a check which ends the application in another way.
    ended = False

    def __init__(self, under=()):
        """`under` is a command that watches the application, such as strace."""
        App.count += 1
        if os.environ["APP"].endswith("in-sandbox.sh") and "MAILSTRONAUT_SANDBOX_RUNTIME" not in os.environ:
            Portal()
        self.log = folder / f"app-{App.count}.log"
        self.keyboard = None
        self.use_keyboard()
        self.bus = Bus(os.environ["A11Y_ADDRESS"])
        self.listen(False)
        self.process = subprocess.Popen([*under, os.environ["APP"], "--config", str(config)], stdout=self.log.open("w"), stderr=subprocess.STDOUT)
        wait("a window", lambda: self.alive() and "io.github.eduardz1.Mailstronaut" in run("swaymsg", "-t", "get_tree"))
        time.sleep(0.5)
        self.listen(True)
        wait("the names of what is on the screen", lambda: key("Escape") or len(self.nodes()) > 5)

    @staticmethod
    def listen(on):
        """Say to the application that a screen reader is there, or that none is."""
        question = ("org.a11y.Bus", "/org/a11y/bus"), "org.freedesktop.DBus.Properties", "Set", "ssv"
        Bus(os.environ["DBUS_SESSION_BUS_ADDRESS"]).ask([(*question, ("org.a11y.Status", "IsEnabled", ("b", on)))])

    def use_keyboard(self):
        """A keyboard which stays. Without it, a new window gets a key before the layout, and GPUI ends."""
        if self.keyboard:
            self.keyboard.kill()
        self.keyboard = subprocess.Popen(["wtype", "-k", "Escape", "-s", "600000"])

    def __enter__(self):
        return self

    def __exit__(self, failure, *_):
        try:
            if failure:
                print("See", folder, flush=True)
                self.picture("failed")
                (folder / "failed.txt").write_text("\n".join(f"{node.role:4} {node.box} {node.name!r}" for node in self.nodes()))
            elif not self.ended:
                self.close()
        finally:
            self.process.kill()
            # The next one cannot start while this one still has its name on the bus.
            self.process.wait()
            self.keyboard.kill()

    def alive(self):
        assert self.process.poll() is None, "the application ended:\n" + "\n".join(self.log.read_text().splitlines()[-12:])
        return True

    def close(self):
        run("swaymsg", '[app_id="io.github.eduardz1.Mailstronaut"] kill')
        assert self.process.wait(timeout=20) == 0
        assert "panicked" not in self.log.read_text()

    def nodes(self):
        """Everything named on the screen, from top to bottom of the tree."""
        self.alive()
        layer, nodes = [("org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root")], []
        item = "org.a11y.atspi.Accessible"
        while layer:
            questions = []
            for place in layer:
                questions += [(place, "org.freedesktop.DBus.Properties", "Get", "ss", (item, "Name")),
                              (place, item, "GetRole", None, ()), (place, item, "GetState", None, ()),
                              (place, item, "GetChildren", None, ())]
            answers, below = self.bus.ask(questions), []
            for index, place in enumerate(layer):
                name, role, states, children = answers[index * 4 : index * 4 + 4]
                # A part which went away while it was read.
                if None in (name, role, states, children):
                    continue
                nodes.append(Node(self, place, name[0][1], role[0], states[0][0] if states[0] else 0))
                below += map(tuple, children[0])
            layer = below
        return nodes

    def all(self, name="", role=None):
        """Every part whose name has `name` in it, and the ones called exactly that first."""
        found = [node for node in self.nodes() if name in node.name and role in (None, node.role)]
        return sorted(found, key=lambda node: node.name != name)

    def has(self, name, role=None):
        return bool(self.all(name, role))

    def find(self, name, role=None, seconds=10):
        return wait(f"{name!r} on the screen", lambda: self.all(name, role), seconds)[0]

    def gone(self, name, role=None, seconds=10):
        wait(f"{name!r} to go away", lambda: not self.has(name, role), seconds)

    def press(self, across, down, button="button1"):
        pointer("set", across, down)
        pointer("press", button)
        pointer("release", button)
        time.sleep(0.2)

    def still(self, name, role=None):
        """A part which stopped moving: a dialog slides in, and a page is filled step by step."""
        before = None
        while True:
            node = self.find(name, role)
            now = node.box
            if now == before:
                return node
            before = now
            time.sleep(0.1)

    def click(self, name, role=None):
        self.still(name, role).click()

    def focus(self, name):
        """Wait until the keyboard is on the part called `name`."""
        wait(f"the keyboard on {name!r}", lambda: any(node.focused for node in self.all(name)), 10)

    def search(self, words):
        """Search for something else. A busy computer takes a while to put the keyboard there."""
        key("ctrl", "k")
        self.focus("Search mail")
        write(words, replace=True)

    def focused(self):
        return [node.name for node in self.nodes() if node.focused]

    def rows(self):
        """The names of the rows of a list, once it has stopped changing."""
        before = None
        while True:
            now = [node.name for node in self.all(role=ROW) if node.name]
            if now == before:
                return now
            before = now
            time.sleep(0.25)

    def arrived(self):
        """Wait until all mail is there and what needs attention went to the top."""
        self.find("Updated", seconds=30)
        self.rows()
        return self

    def open(self, words, says):
        """Open a message from the list, and wait until its page says this."""
        # Out of a message over the list. Where there are rows beside it, Escape could clear the search.
        if not self.rows() and self.has("Back to the list"):
            key("Escape")
            self.gone("Back to the list")
            self.rows()
        self.click(words, ROW)
        self.page(says)

    def page(self, says):
        wait(f"a message with {says!r}", lambda: any(says in node.name for node in self.all(role=PAGE)))

    def reload(self):
        """Read the configuration again, as after `home-manager switch`."""
        key("ctrl", "shift", "r")

    def picture(self, name):
        run("grim", folder / f"{name}.png", timeout=15)
