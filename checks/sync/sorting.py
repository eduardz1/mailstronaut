"""Mail like one message is sorted into a folder: what is there already at once, new mail as it
arrives, and what is meant for the reader still asks for attention there."""

import json
import time

from between import Line, Other
from ui import BUTTON, ENTRY, ITEM, PLACE, ROW, App, Portal, config, deliver, key, run, say, settings, wait, write

line = Line()
other = Other(line)
CHECK = 7
ENABLED = 1 << 8
config.write_text(config.read_text().replace("priority.enabled", "notifications.showPreview = true; priority.enabled"))
desktop = Portal().folder / "notifications.jsonl"


def forge(box, subject, text, age=0, project="api", reason=None, who="GitLab"):
    """What GitLab sends."""
    forge.count += 1
    headers = [("List-Id", f"acme/{project} <7.{project}.acme.gitlab.example.test>"), ("X-GitLab-Project", project)]
    headers += [("X-GitLab-NotificationReason", reason), ("X-GitLab-Issue-ID", "7")] if reason else [("Auto-Submitted", "auto-generated")]
    deliver(box, f"{who} <gitlab@example.test>", subject, text, age, mid=f"note_{forge.count}@gitlab.example.test", headers=headers)


forge.count = 0
# One project fails all the time. At home it never did.
for week in range(9):
    forge("work", f"api | Failed pipeline for main | {week:08x}", f"Pipeline #{100 + week} failed.", 24 * (7 * week + 1))
    forge("home", f"api | Successful pipeline for main | {week:08x}", f"Pipeline #{200 + week} passed.", 24 * (7 * week + 1))
forge("work", "web | A new release", "Version 2 is out.", 30, project="web")


def places(subject):
    """Where the server has these messages."""
    return {name: found for name in ["INBOX", "GitLab", "Archive"] if (found := len(other.find(name, subject)))}


with App() as app:
    app.arrived()
    app.open("Failed pipeline for main | 00000000", "Pipeline #100 failed.")
    app.click("More", BUTTON)
    app.click("Sort mail like this…", ITEM)
    app.still("Everything from gitlab.example.test · 10 in the inbox")
    app.find("The list acme/api · 9 in the inbox")
    app.find("Mail from gitlab@example.test · 10 in the inbox")
    app.find("10 messages in the inbox match:")
    assert app.find("Name of the new folder", ENTRY).text == "GitLab"
    app.picture("question")
    app.click("Custom conditions")
    app.find("10 messages in the inbox match:")
    app.find("The list acme/api · 9 in the inbox")
    app.picture("exactly")
    # In a small window all of it can still be reached.
    run("swaymsg", "output", "HEADLESS-1", "mode", "560x460")
    time.sleep(1)
    app.picture("small")
    save = app.still("Save", BUTTON).box
    assert save[0] + save[2] <= 560, save
    run("swaymsg", "output", "HEADLESS-1", "mode", "1440x900")
    app.still("Save", BUTTON)
    app.click("Everything from gitlab.example.test")
    app.click("Save", BUTTON)
    wait("the rule in the configuration", lambda: settings()["accounts"][0].get("rules"))
    app.find("Rule saved. Moved 10 messages.", seconds=20)
    app.picture("sorted")
    app.click("Undo", BUTTON)
    app.find("Failed pipeline for main | 00000000", ROW, 20)
    assert places("pipeline") == {"INBOX": 9}, "the server was told too early"
    say("what a new rule moved can be taken back")
    key("ctrl", "comma")
    app.click("work", PLACE)
    app.click("Sort the inbox now", BUTTON)
    app.find("Moved 10 messages.", seconds=20)
    key("ctrl", "1")
    wait("all ten in the new folder", lambda: places("pipeline") == {"GitLab": 9} and places("release") == {"GitLab": 1}, 20)
    say("a rule moves the mail that is there already, however old, to a folder it makes")

    # With the window out of sight, the desktop tells.
    run("swaymsg", "workspace", "2")
    time.sleep(0.5)
    forge("work", "api | Failed pipeline for main | cafecafe", "Pipeline #300 failed.")
    forge("work", "Re: api | Crash at start (#7)", "@work can you look at this?", reason="mentioned", who="Ada Rossi")
    forge("work", "Re: web | Typo (#9)", "Fixed.", reason="subscribed", who="Noor")
    forge("home", "api | Failed pipeline for main | cafecafe", "Pipeline #301 failed.")
    wait("new mail in the folder", lambda: places("cafecafe") == {"GitLab": 1} and places("Crash") == {"GitLab": 1}, 20)
    say("new mail is sorted as it arrives")

    def told():
        lines = desktop.read_text().splitlines() if desktop.exists() else []
        return [note["body"] for note in map(json.loads, lines) if note.get("add") == "new-mail-work"]

    wait("the desktop to tell of the mention", lambda: any("Crash at start" in body for body in told()), 20)
    time.sleep(2)
    assert len(told()) == 1 and "cafecafe" not in told()[0] and "Typo" not in told()[0], told()
    run("swaymsg", "workspace", "1")
    say("the desktop tells of mail in a folder only if it needs attention")

    key("ctrl", "1")
    wanted = app.find("Crash at start", ROW, 20).name
    assert "Needs attention" in wanted, wanted
    failed = [name for name in app.rows() if "cafecafe" in name]
    assert len(failed) == 1 and "home" in failed[0] and "Needs attention" in failed[0], failed
    assert not app.has("Typo", ROW)
    app.picture("attention")
    say("what is unusual or meant for the reader needs attention, and what always happens does not")

    app.click("Crash at start", ROW)
    app.page("can you look at this?")
    time.sleep(1)
    app.picture("mentioned")
    key("alt", "e")
    wait("it in the archive", lambda: places("Crash") == {"Archive": 1}, 20)
    say("such mail can be put away from there")

    # A move by hand can become a rule.
    app.search("Minutes of the weekly meeting 5")
    app.open("Minutes of the weekly meeting 5", "synthetic message 32")
    app.click("Move to folder", BUTTON)
    app.find("Search folders…", ENTRY)
    write("GitLab")
    app.rows()
    key("Down")
    key("Return")
    app.click("Always do this…", BUTTON)
    app.still("Mail from sender10@example.test")
    wait("the folder to be chosen already", lambda: app.find("Save", BUTTON).states & ENABLED)
    app.picture("always")
    key("Escape")
    say("a move by hand can become a rule")

    key("ctrl", "comma")
    app.click("work", PLACE)
    app.find("List ends with “.gitlab.example.test”, or sender ends with “@gitlab.example.test”")
    app.picture("settings")
    app.click("Change, rule 1", BUTTON)
    app.still("Change this rule")
    app.click("Marks and attention", BUTTON)
    app.click("Mark as read, unless it answers me or mentions me", CHECK)
    app.picture("change")
    app.click("Save", BUTTON)
    wait("the change", lambda: settings()["accounts"][0]["rules"][0].get("markRead"))
    say("a rule can be changed")

    # A folder which another program removed.
    other.ask(other.select, "INBOX")
    other.ask(other.delete, "GitLab")
    key("ctrl", "1")
    app.search("")
    key("ctrl", "r")
    app.find("The folder “GitLab” is gone.", seconds=20)
    app.picture("gone")
    forge("work", "api | Failed pipeline for main | deadbeef", "Pipeline #400 failed.")
    key("ctrl", "r")
    app.find("deadbeef", ROW, 20)
    app.click("Change rule", BUTTON)
    app.still("Change this rule")
    app.find("Choose another one.")
    app.picture("another")
    app.click("Move to")
    app.find("Search folders…", ENTRY)
    write("Archive")
    app.rows()
    key("Down")
    key("Return")
    app.find("1 message in the inbox matches:")
    app.click("Also move this message now", CHECK)
    app.click("Save", BUTTON)
    wait("the other folder", lambda: settings()["accounts"][0]["rules"][0]["moveTo"] == "archive")
    app.gone("The folder “GitLab” is gone.")
    wait("the failure in the archive", lambda: len(other.find("Archive", "deadbeef")) == 1, 20)
    say("a missing folder is told, and mail waits in the inbox until there is another one")

    key("ctrl", "comma")
    app.click("work", PLACE)
    app.click("Remove, rule 1", BUTTON)
    app.still("Remove this rule?")
    app.picture("remove")
    app.click("Remove", BUTTON)
    wait("no rule in the file", lambda: not settings()["accounts"][0].get("rules"))
    app.find("No rules yet.")
    config.write_text(config.read_text().replace("managed = false;", "managed = true;"))
    app.reload()
    app.click("Back to mail", BUTTON)
    app.click("deadbeef", ROW) if app.has("deadbeef", ROW) else app.click("Seminar tomorrow", ROW)
    app.click("More", BUTTON)
    app.click("Sort mail like this…", ITEM)
    app.still("Mail from seminars@example.test")
    app.find("Copy as Nix", BUTTON)
    app.picture("elsewhere")
    say("a rule can be removed")
