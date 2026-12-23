"""Write a realistic, wholly synthetic set of mailboxes for everyday-use acceptance.

usage: corpus.py MAILDIR_ROOT [BULK]   (one maildir per account is created beneath it)
"""

import base64
import datetime
import email.message
import email.policy
import email.utils
import os
import pathlib
import struct
import sys
import zlib

root = pathlib.Path(sys.argv[1])
bulk = int(sys.argv[2]) if len(sys.argv) > 2 else 60
now = datetime.datetime.now(datetime.timezone.utc)
count = 0


def png(width, height, pixel):
    """An image generated here; nothing is downloaded."""
    rows = b"".join(
        b"\0" + b"".join(bytes(pixel(x / width, y / height)) for x in range(width))
        for y in range(height)
    )
    chunk = lambda kind, data: (
        struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    )
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(rows))
        + chunk(b"IEND", b"")
    )


HERO = png(600, 220, lambda x, y: (int(40 + 180 * x), int(90 + 90 * y), int(200 - 80 * x)))
LOGO = png(120, 32, lambda x, y: (20, 110, 90) if (x * 8) % 2 < 1 else (240, 180, 40))


def send(box, folder, sender, subject, age, text=None, html=None, seen=True, flagged=False,
         mid=None, refs=(), images=(), files=(), to=None, extra=(), meeting=None):
    global count
    count += 1
    message = email.message.EmailMessage(policy=email.policy.SMTP)
    message["From"] = sender
    message["To"] = to or f"{box}@example.test"
    message["Subject"] = subject
    message["Date"] = email.utils.format_datetime(now - age)
    message["Message-ID"] = f"<{mid or f'mail-{count}'}@example.test>"
    if refs:
        message["References"] = " ".join(f"<{ref}@example.test>" for ref in refs)
        message["In-Reply-To"] = f"<{refs[-1]}@example.test>"
    for name, value in extra:
        message[name] = value
    if text is not None:
        message.set_content(text)
    if html is not None:
        if text is None:
            message.set_content(html, subtype="html")
        else:
            message.add_alternative(html, subtype="html")
        part = message if text is None else message.get_payload()[-1]
        for cid, data in images:
            part.add_related(data, "image", "png", cid=f"<{cid}>", disposition="inline")
    if meeting:
        # As Google and Outlook do: an alternative that programs read, beside the words.
        method, data = meeting
        message.add_alternative(data, subtype="calendar", params={"method": method})
    for name, kind, data in files:
        main, sub = kind.split("/")
        message.add_attachment(data, maintype=main, subtype=sub, filename=name)
    base = root / box
    if folder != "INBOX":
        base = base / f".{folder}"
    for part in ("new", "cur", "tmp"):
        (base / part).mkdir(parents=True, exist_ok=True)
    flags = ("F" if flagged else "") + ("S" if seen else "")
    stamp = int((now - age).timestamp())
    path = base / "cur" / f"{stamp}.M{count}.synthetic:2,{flags}"
    path.write_bytes(message.as_bytes())
    # The server reports the file time as the arrival time.
    os.utime(path, (stamp, stamp))


hours = lambda n: datetime.timedelta(hours=n)
days = lambda n: datetime.timedelta(days=n)
soon = lambda n: (now + days(n)).strftime("%-d %B %Y")

NEWSLETTER = """<html><head><style>
body{margin:0;padding:0;background-color:#f4f4f7;font-family:Helvetica,Arial,sans-serif}
.btn{background:#1a73e8;color:#ffffff;border-radius:6px;padding:14px 28px;text-decoration:none;display:inline-block;font-weight:bold}
h1{font-size:26px;color:#1f2933;margin:0 0 12px} p{font-size:16px;line-height:26px;color:#3e4c59}
</style></head><body bgcolor="#f4f4f7"><table width="100%%" cellpadding="0" cellspacing="0" bgcolor="#f4f4f7"><tr><td align="center" style="padding:24px">
<table width="600" cellpadding="0" cellspacing="0" style="background:#ffffff;border-radius:8px;border:1px solid #e4e7eb">
<tr><td style="padding:24px 32px;border-bottom:1px solid #e4e7eb"><img src="cid:logo" width="120" height="32" alt="Orbit Weekly"></td></tr>
<tr><td><img src="cid:hero" width="600" height="220" alt="Hero" style="display:block"></td></tr>
<tr><td style="padding:32px"><h1>The quiet return of small telescopes</h1>
<p>Observatories are putting one-metre mirrors back to work. This week: what changed, who is using them, and why it matters for your research.</p>
<p><a class="btn" href="https://example.test/read">Read the full story</a></p></td></tr>
%s
<tr><td style="padding:24px 32px;background:#1f2933;color:#cbd2d9;font-size:13px;line-height:20px">You receive this because you subscribed.<br><a href="mailto:editor@example.test?subject=About%%20this%%20issue" style="color:#9fb3c8">Write to the editor</a> · <a href="https://example.test/unsubscribe" style="color:#9fb3c8">Unsubscribe</a></td></tr>
</table></td></tr></table></body></html>"""
STORY = """<tr><td style="padding:8px 32px 24px"><table width="100%%"><tr><td width="130" valign="top"><img src="cid:logo" width="110" height="80" alt=""></td>
<td valign="top"><p style="margin:0"><b>Story %d.</b> Spectra from a borrowed instrument show how much a patient schedule can do.</p>
<p style="margin:8px 0 0;font-size:14px;color:#7b8794">4 min read · <a href="https://example.test/%d">Continue</a></p></td></tr></table></td></tr>"""

GITHUB = """<div style="font-family:-apple-system,Segoe UI,sans-serif;font-size:14px;color:#1f2328"><p><b>rowan</b> left a comment (orbit/telescope#418)</p>
<p>The new scheduler passes on my machine. Two things before merging:</p><ol><li>Rename <code style="background:#f6f8fa;padding:2px 5px;border-radius:4px">next_slot</code>.</li><li>Cover the leap-second case.</li></ol>
<pre style="background:#f6f8fa;padding:12px;border-radius:6px;font-size:12px">fn next_slot(now: Instant) -&gt; Option&lt;Slot&gt; {
    self.slots.iter().find(|slot| slot.start &gt; now)
}</pre>
<p style="font-size:small;color:#666">—<br>Reply to this email directly or <a href="https://example.test/418">view it online</a>.</p></div>"""

OUTLOOK = """<html xmlns:o="urn:schemas-microsoft-com:office:office"><head><style><!--
p.MsoNormal{margin:0cm;font-size:11.0pt;font-family:"Calibri",sans-serif} a{color:#0563C1} --></style></head>
<body lang="EN-GB" link="#0563C1"><div class="WordSection1"><p class="MsoNormal"><span style="color:black">Dear all,</span></p><p class="MsoNormal">&nbsp;</p>
<p class="MsoNormal"><span style="color:black">Please send your thesis committee form by <b>%s</b>. Late forms cannot be processed before the holidays.</span></p>
<p class="MsoNormal">&nbsp;</p><table border="1" cellspacing="0" cellpadding="6" style="border-collapse:collapse;border:solid windowtext 1.0pt"><tr><td style="background:#D9E2F3"><b>Step</b></td><td style="background:#D9E2F3"><b>Who</b></td></tr>
<tr><td>Fill in the form</td><td>Candidate</td></tr><tr><td>Sign</td><td>Supervisor</td></tr></table><p class="MsoNormal">&nbsp;</p>
<p class="MsoNormal"><span style="font-size:10.0pt;color:#1F497D">Doctoral Office<br>Example University</span></p></div></body></html>"""

RECEIPT = """<body style="background:#fff"><table align="center" width="480" style="font-family:Arial;color:#333"><tr><td style="padding:20px;background:linear-gradient(#0a7,#085);color:#fff;font-size:22px">Payment received</td></tr>
<tr><td style="padding:20px"><table width="100%" style="border-collapse:collapse">""" + "".join(
    f'<tr style="background:{"#fafafa" if n % 2 else "#ffffff"}"><td style="padding:10px;border-bottom:1px solid #ddd">Item {n}</td><td align="right" style="padding:10px;border-bottom:1px solid #ddd">€{n * 7}.50</td></tr>'
    for n in range(1, 7)
) + """</table><p style="font-size:20px"><b>Total: €157.50</b></p><p style="background:#fff3cd;border:1px solid #ffe69c;padding:12px;color:#664d03">Your card ending 0000 was charged.</p></td></tr></table></body>"""

# Pictures on the web, one of them there only to report the opening. Neither is loaded unasked;
# MAILSTRONAUT_DAILY_PICTURE can name a real public one to try "Load images" with.
PICTURE = os.environ.get("MAILSTRONAUT_DAILY_PICTURE", "https://images.example.test/banner.png")
FRENCH = """<html><body style="margin:0;background:#eef1f6;font-family:Arial,sans-serif;color:#1e2a3a"><table width="100%" cellpadding="0" cellspacing="0"><tr><td align="center" style="padding:24px">
<table width="600" cellpadding="0" cellspacing="0" style="background:#ffffff"><tr><td style="padding:16px 28px;background:#14375e;color:#ffffff"><img src="cid:logo" width="60" height="16" alt="Logo"> <b>Direction des finances publiques</b></td></tr>
<tr><td style="padding:24px 28px;font-size:15px;line-height:23px"><h1 style="font-size:22px;margin:0 0 12px">Votre dossier est incomplet</h1>
<p>Madame, Monsieur,</p>
<p>Nous avons bien reçu votre déclaration de revenus. Après vérification, il manque encore <b>deux pièces justificatives</b> pour que votre dossier puisse être traité.</p>
<table width="100%" cellpadding="8" style="border:1px solid #c9d3e0;font-size:14px"><tr style="background:#eef1f6"><th align="left">Document</th><th align="left">État</th></tr><tr><td>Attestation de l'employeur</td><td>Manquante</td></tr><tr><td>Relevé d'identité bancaire</td><td>Illisible</td></tr></table>
<p>Merci de nous les transmettre avant le <b>30 janvier 2027</b>, faute de quoi une majoration de 10 % pourra être appliquée. Vous pouvez aussi <a href="https://impots.example.test/rdv">prendre rendez-vous</a> avec un conseiller.</p>
<p style="text-align:center"><a href="https://impots.example.test/depot" style="background:#14375e;color:#ffffff;padding:12px 24px;text-decoration:none">Déposer mes documents</a></p>
<p>Veuillez agréer, Madame, Monsieur, l'expression de nos salutations distinguées.</p></td></tr></table></td></tr></table></body></html>"""

REMOTE = """<html><head><title>PAGE TITLE</title></head><body style="margin:0;background:#eeeeee"><center><table width="560" style="background:#fff;font-family:Georgia,serif"><tr><td><img src="%s" width="560" height="180" alt="Winter catalogue"></td></tr>
<tr><td style="padding:28px;color:#222"><h2 style="color:#b3261e">Everything for a longer night</h2><p>Red torches, warm gloves and star charts are 20%% off until %s.</p>
<a href="https://example.test/shop" style="background:#b3261e;color:#fff;padding:12px 24px;text-decoration:none">Shop now</a></td></tr></table></center><img src="https://tracker.example.test/o.gif" width="1" height="1"></body></html>""" % (PICTURE, soon(6))

DARKAWARE = """<style>body{background:#fff;color:#111}.card{background:#f0f4ff;padding:20px;border-radius:8px}@media (prefers-color-scheme:dark){body{background:#101418;color:#e8eaed}.card{background:#1c2430}}</style>
<div class="card"><h2>Your weekly report</h2><p>Three alerts, no incidents. This email carries its own dark colours.</p></div>"""

# The first account: work.
send("work", "INBOX", "Doctoral Office <doctoral@example.test>", "Thesis committee form due soon", hours(1), html=OUTLOOK % soon(3), seen=False,
     files=[("committee-form.pdf", "application/pdf", b"%PDF-1.4 synthetic")])
send("work", "INBOX", "Orbit Weekly <news@example.test>", "The quiet return of small telescopes", hours(2.2), text="The quiet return of small telescopes\n\nRead it online.",
     html=NEWSLETTER % "".join(STORY % (n, n) for n in range(1, 9)), images=[("logo", LOGO), ("hero", HERO)], seen=False)
chain = []
people = ["Ada Rossi <ada@example.test>", "Noor Haddad <noor@example.test>", "Work Reader <work@example.test>"]
lines = [
    "Hi both,\n\nI put the first draft of the observing proposal in the shared folder. Section 3 still needs the exposure table.\n\nAda",
    "Thanks! I can do the exposure table tonight. Do we keep the backup target?\n\nNoor",
    "Yes, keep it. I would shorten the introduction by a paragraph though.",
    "Done, both. New version attached.\n\nNoor",
    f"This looks ready. Could you approve it before {soon(1)} so I can submit?\n\nAda",
]
for index, line in enumerate(lines):
    quoted = "" if not index else "\n\nOn an earlier day, someone wrote:\n" + "\n".join("> " + part for part in lines[index - 1].splitlines())
    sender = people[index % 3 if index < 4 else 0]
    mine = sender.startswith("Work")
    send("work", "Sent" if mine else "INBOX", sender, "Observing proposal, first draft" if not index else "Re: Observing proposal, first draft",
         hours(30 - index * 6), text=line + quoted + "\n", mid=f"proposal-{index}", refs=chain[:], seen=index < 4,
         to="Ada Rossi <ada@example.test>, Noor Haddad <noor@example.test>" if mine else None,
         files=[("proposal-v2.pdf", "application/pdf", b"%PDF-1.4 synthetic")] if index == 3 else ())
    chain.append(f"proposal-{index}")
send("work", "INBOX", "rowan <notifications@example.test>", "Re: [orbit/telescope] Replace the scheduler (#418)", hours(8), text="rowan left a comment", html=GITHUB, seen=False)
send("work", "INBOX", "Seminars <seminars@example.test>", "Seminar tomorrow at 14:00, room 204", hours(20),
     text="Dear colleagues,\n\nTomorrow at 14:00 in room 204: \"Scheduling under uncertainty\".\nPlease register: https://example.test/register\n\nBest regards", flagged=True)
send("work", "INBOX", "Monitoring <monitor@example.test>", "Your weekly report", days(3), html=DARKAWARE)
send("work", "Sent", "Work Reader <work@example.test>", "Room for the seminar", hours(19), to="Seminars <seminars@example.test>", text="Is room 204 large enough? We expect forty people.\n")
send("work", "Sent", "Work Reader <work@example.test>", "Badge", days(4), to="front-desk@example.test", text="I will collect my badge on Monday.\n")
send("work", "INBOX", "Service des impôts <impots@example.test>", "Votre déclaration de revenus : pièces manquantes", hours(1.5), html=FRENCH, images=[("logo", LOGO)], seen=False)
send("work", "INBOX", "Claire Martin <claire@example.test>", "Réunion décalée", hours(6), text="Bonjour,\n\nLa réunion d'équipe est décalée d'une demi-heure, on se retrouve donc à 14h30 en salle B204.\nLe programme est ici : https://example.test/programme\n\nPeux-tu apporter le compte rendu de la semaine dernière ?\n\nMerci et à demain,\nClaire\n")
send("work", "INBOX", "Ufficio Studenti <studenti@example.test>", "Iscrizione al corso di laurea", hours(9), text="Gentile studente,\n\nla informiamo che la domanda di iscrizione è stata accettata. Per completare la procedura è necessario pagare la prima rata entro la fine del mese.\n\nCordiali saluti\nUfficio Studenti\n")
# Meetings: a question, one every week, one called off, and an answer to one's own.
def event(method, uid, title, start, length, *lines, guests=("work", "noor", "claire"), organizer="Ada Rossi:mailto:ada@example.test"):
    stamp = lambda moment: moment.strftime("%Y%m%dT%H%M%S")
    begin = (now + days(start)).replace(hour=14, minute=0, second=0)
    zone = "BEGIN:VTIMEZONE\nTZID:Romance Standard Time\nBEGIN:STANDARD\nDTSTART:16010101T030000\nTZOFFSETFROM:+0200\nTZOFFSETTO:+0100\nRRULE:FREQ=YEARLY;BYDAY=-1SU;BYMONTH=10\nEND:STANDARD\nEND:VTIMEZONE"
    people = [f"ATTENDEE;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{guest}@example.test" for guest in guests]
    return method, "\r\n".join(("BEGIN:VCALENDAR\nVERSION:2.0\nPRODID:-//Synthetic//EN\nMETHOD:" + method + "\n" + zone + "\nBEGIN:VEVENT\nUID:" + uid + "\nDTSTAMP:" + stamp(now) + "Z\nORGANIZER;CN=" + organizer + "\n" + "\n".join(people)
        + f"\nSUMMARY:{title}\nDTSTART;TZID=Romance Standard Time:{stamp(begin)}\nDTEND;TZID=Romance Standard Time:{stamp(begin + hours(length))}\n" + "\n".join(lines) + "\nEND:VEVENT\nEND:VCALENDAR\n").replace("\n\n", "\n").split("\n"))


send("work", "INBOX", "Ada Rossi <ada@example.test>", "Invitation: Observing plan", hours(1), text="Let us go through the targets for the spring.\n",
     html="<p>Let us go through the <b>targets for the spring</b>.</p>", seen=False, meeting=event("REQUEST", "plan-1", "Observing plan", 13, 1, "LOCATION:Room B204\\, second floor", "SEQUENCE:0"))
send("work", "INBOX", "Ada Rossi <ada@example.test>", "Weekly group meeting", hours(3), text="Every Tuesday from now on.\n", seen=False,
     meeting=event("REQUEST", "weekly-1", "Weekly group meeting", 6, .5, "RRULE:FREQ=WEEKLY;BYDAY=TU;COUNT=20", "LOCATION:https://meet.example.test/group"))
send("work", "INBOX", "Ada Rossi <ada@example.test>", "Cancelled: Mirror cleaning", hours(7), text="We have to move this to spring.\n",
     meeting=event("CANCEL", "mirror-1", "Mirror cleaning", 9, 3, "STATUS:CANCELLED", "SEQUENCE:1"))
send("work", "INBOX", "Noor Haddad <noor@example.test>", "Accepted: Budget review", hours(8), text="Noor Haddad has accepted.\n",
     meeting=("REPLY", event("REPLY", "budget-1", "Budget review", 15, 1, guests=("noor",), organizer="Work Reader:mailto:work@example.test")[1].replace("NEEDS-ACTION;RSVP=TRUE", "ACCEPTED;CN=Noor Haddad")))
# The second account: home.
send("home", "INBOX", "Lamp & Lens <shop@example.test>", "Everything for a longer night, 20% off", hours(4), html=REMOTE, seen=False)
send("home", "INBOX", "Payments <receipts@example.test>", "Payment received: €157.50", hours(26), html=RECEIPT)
send("home", "INBOX", "Marta Bianchi <marta@example.test>", "Dinner on Friday?", hours(5), text="Hey! Are you free on Friday evening? Luca is in town.\n\nLet me know by Thursday so I can book 🍝\n\nMarta\n", seen=False)
send("home", "INBOX", "Housing Office <housing@example.test>", "Rent contract: please sign", days(2), text=f"Hello,\n\nPlease sign and return the attached contract by {soon(8)}.\n\nHousing Office\n",
     files=[("contract.pdf", "application/pdf", b"%PDF-1.4 synthetic"), ("house-rules.txt", "text/plain", b"Synthetic rules")])
topics = ["Minutes of the weekly meeting", "Server maintenance window", "Your library loan", "Draft agenda", "Photos from the hike", "Travel confirmation", "Question about the dataset", "Call for papers"]
for index in range(bulk):
    box = ("work", "home")[index % 2]
    send(box, ("INBOX", "Archive")[index % 5 == 0], f"Sender {index % 11} <sender{index % 11}@example.test>", f"{topics[index % 8]} {index // 8 + 1}",
         days(3 + index * 0.7), text=f"Hello,\n\nThis is synthetic message {index} about {topics[index % 8].lower()}.\n\nRegards,\nSender {index % 11}\n")
print(count, "synthetic messages")
