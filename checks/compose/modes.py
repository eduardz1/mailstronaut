"""A message written with the keys of Helix and of Vim: commands go to the text and letters do not,
Undo takes back a step at a time, and Escape never leaves the text."""

import json
import re
import time

from ui import App, config, copied, key, query, say, wait, write

keymap = config.parent / "keymap.nix"


def body():
    return app.find("Message body").text.removesuffix("\n")


def press(keys):
    """Keys that are commands. A keyboard has Shift for a capital letter, and `wtype` has not."""
    for capital, others in re.findall(r"([A-Z])|([^A-Z]+)", keys):
        key("shift", capital.lower()) if capital else write(others)


def shows(text, mode="Normal"):
    assert not app.has("refresh before retrying"), "the draft is saved each time"
    try:
        wait("the text", lambda: body() == text, 5)
        wait("the mode", lambda: app.has(mode), 5)
    except AssertionError as late:
        app.picture("late")
        modes = [node.name for node in app.nodes() if node.name.split(" ")[0] in ("Normal", "Select", "Visual", "Insert", "Replace")]
        raise AssertionError(f"{body()!r} in {modes}, not {text!r} in {mode}") from late


def chosen():
    """The row of the list that has the keyboard."""
    return [name for name in app.focused() if " · " in name]


def walk(last):
    """The list has the keys of the mode as well."""
    key("ctrl", "l")
    key("Down")
    press("gg")
    first = wait("a chosen row", chosen)
    press("j")
    second = wait("the next row", lambda: chosen() not in ([], first) and chosen())
    press("k")
    wait("the first row again", lambda: chosen() == first)
    press(last)
    wait("the last row", lambda: chosen() not in ([], first, second))
    press("gg")
    wait("the first row again", lambda: chosen() == first)


def compose(mode):
    keymap.write_text(f'{{ mode = "{mode}"; }}')
    app.reload()
    time.sleep(1)
    walk("G" if mode == "vim" else "ge")
    key("ctrl", "n")
    app.focus("To recipients")
    key("Tab")
    app.focus("Subject")
    write(mode)
    key("Tab")
    app.focus("Message body")
    app.find("Normal")


def discard():
    app.click("Discard draft")
    app.click("Discard", 43)
    app.gone("Message body")


with App() as app:
    app.arrived()

    compose("helix")
    write("zq")
    shows("")
    write("ione two three")
    shows("one two three", "Insert")
    key("Escape")
    shows("one two three")
    press("ghwd")
    shows("two three")
    key("u")
    shows("one two three")
    key("u")
    shows("")
    press("U")
    shows("one two three")
    say("Helix types, moves and deletes, and what is typed at once is undone at once")

    press("gh2wc")
    shows("one three", "Insert")
    write("6 ")
    key("Escape")
    shows("one 6 three")
    press("%s")
    app.focus("Select matches")
    write("e")
    app.picture("helix")
    key("Return")
    app.focus("Message body")
    press("r3")
    shows("on3 6 thr33")
    write(",glo- a")
    key("Return")
    write("b")
    key("Escape")
    shows("on3 6 thr33\n• a\n• b")
    press("gg")
    press("vjd")
    shows(" a\n• b")
    write("%")
    key("ctrl", "b")
    write(" y")
    wait("the clipboard", lambda: copied() == " a\n• b")
    write(";")
    write("u")
    say("Helix has many cursors, lists, lines of the screen, and the clipboard")

    write("/")
    app.focus("Search")
    key("Escape")
    app.focus("Message body")
    write("ff")
    write("i")
    app.find("Insert")
    key("Escape")
    app.find("Normal")
    key("Escape")
    app.focus("Message body")
    say("Escape stops one thing at a time, and does not leave the text")
    discard()

    compose("vim")
    write("ione two three")
    shows("one two three", "Insert")
    key("Escape")
    press("bdw")
    shows("one two ")
    write("u")
    shows("one two three")
    key("ctrl", "r")
    shows("one two ")
    write("0cwsix")
    shows("six two ", "Insert")
    key("Escape")
    write("w.")
    shows("six six ")
    press("yyp")
    shows("six six \nsix six ")
    press("gkA!")
    key("Escape")
    shows("six six !\nsix six ")
    press("vG")
    app.find("Visual")
    app.picture("vim")
    press("dggdG")
    shows("")
    press("oa")
    key("Return")
    write("b")
    key("ctrl", "w")
    write("c")
    key("Escape")
    shows("\na\nc")
    say("Vim has operators, repeats, and undoes")
    press("ggdGiab ab")
    key("Escape")
    write("0/")
    app.focus("Search")
    write("b a")
    key("Return")
    app.focus("Message body")
    write("x")
    shows("a ab")
    key("Tab")
    key("BackSpace")
    shows("a ab")
    say("Vim searches, and other keys do not type")
    press("ggdG3iz ")
    key("Escape")
    shows("z z z ")
    press("0D")
    write("ia")
    key("Return")
    write("b")
    key("Return")
    write("c")
    key("Escape")
    press("ggV")
    key("ctrl", "d")
    write("d")
    shows("c")
    say("Vim types as often as a count says, and selects lines by half a page")
    discard()

    keymap.write_text('{ mode = "vim"; bindings = [ { context = "MessageBody > Input"; keys = { "ctrl-j" = [ "vim::Type" "d d" ]; }; } ]; }')
    app.reload()
    key("ctrl", "n")
    app.focus("To recipients")
    key("Tab")
    key("Tab")
    app.focus("Message body")
    write("ione")
    key("Escape")
    key("ctrl", "j")
    shows("")
    say("a shortcut can press keys of Vim")
    write("i")
    key("ctrl", "b")
    write("bold")
    key("ctrl", "b")
    write(" plain")
    key("Escape")
    write("0x$rm")
    shows("old plaim")
    saved = wait("the draft", lambda: [draft for row in query("SELECT content FROM drafts WHERE closed=0") if (draft := json.loads(row[0]))["body"].strip() == "old plaim"])
    bold = 1
    assert saved[0]["styles"] == [{"start": 0, "end": len("old"), "style": bold}], saved[0]["styles"]
    say("what is bold stays so, whatever a command does to it")
    write("ox")
    key("Escape")
    press("gg0")
    key("ctrl", "v")
    write("j")
    press("I")
    write("z ")
    key("Escape")
    shows("z old plaim\nz x")
    saved = wait("the draft", lambda: [draft for row in query("SELECT content FROM drafts WHERE closed=0") if (draft := json.loads(row[0]))["body"].strip() == "z old plaim\nz x"])
    assert [(style["end"], style["style"]) for style in saved[0]["styles"]] == [(len("z old"), bold)], saved[0]["styles"]
    say("what is typed at two cursors leaves what is between them as it is")
    discard()
