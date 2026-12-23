"""How fast messages open, and what the application costs while its window is closed. It prints what
it measured and only fails far outside of it: a software-drawn window is no measure of a real one."""

import os
import pathlib
import statistics
import time

from ui import App, colour, config, deliver, key, run, say, screen, wait

COUNT = 60


def shade(number):
    return 16 + number % 16 * 12, 40 + number // 16 * 40, 90


def message(number, paragraphs):
    red, green, blue = shade(number)
    text = "".join(f"<p>Paragraph {part} with ordinary words, to have something to lay out.</p>" for part in range(paragraphs))
    deliver("work", "Speed <speed@example.test>", f"Speed {number:02}", "Plain.", 0.01 * (number + 1),
            html=f'<div style="height:120px;background:rgb({red},{green},{blue})"></div>{text}')


for number in range(COUNT):
    message(number, 1500 if number == 0 else 3)
config.write_text(config.read_text().replace("priority.enabled = true;", "priority.enabled = false;\n  background = { enabled = true; };"))


def memory():
    status = pathlib.Path(f"/proc/{app.process.pid}/status").read_text()
    return int(status.split("VmRSS:")[1].split()[0]) // 1024


def busy():
    """Seconds of work so far."""
    fields = pathlib.Path(f"/proc/{app.process.pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


def opened(number):
    """Open the selected message, and give the milliseconds until its colour is on the screen."""
    began = time.perf_counter()
    run("wtype", "-k", "Return")
    width, _, _ = size
    while True:
        pixels = screen()[2]
        if pixels[(spot[1] * width + spot[0]) * 3 :][:3] == bytes(shade(number)):
            return (time.perf_counter() - began) * 1000
        assert time.perf_counter() - began < 5, f"message {number} did not appear"


with App() as app:
    app.arrived()
    key("ctrl", "l")
    key("Down")
    key("Return")
    left, top, wide, _ = wait("the long message", lambda: colour(*shade(0)))
    size, spot = screen(), (left + wide // 2, top + 60)
    times, begin = [], 0
    for number in range(1, COUNT):
        run("wtype", "-k", "Down")
        times.append(opened(number))
        if number == 10:
            begin = memory()
    grown = memory() - begin
    run("wtype", *["-k", "Up"] * (COUNT - 1))
    long = opened(0)
    looking = min(opened(0) for _ in range(5))
    print(f"to open a message: {statistics.median(times):.0f} ms, at most {max(times):.0f} ms; "
          f"a very long one: {long:.0f} ms; of which looking takes {looking:.0f} ms")
    print(f"memory: {memory()} MiB, {grown} MiB more after {COUNT - 11} messages")
    assert statistics.median(times) < 1000 and long < 5000 and grown < 120

    run("swaymsg", '[app_id="io.github.eduardz1.Mailstronaut"] kill')
    time.sleep(3)
    before = busy()
    time.sleep(20)
    app.alive()
    print(f"with the window closed: {busy() - before:.2f} s of work in 20 s, {memory()} MiB")
    assert busy() - before < 0.5
    app.ended = True
say("messages open quickly, and a closed window costs next to nothing")
