"""An outgoing server for the everyday session: takes mail over TLS, and brings it to the two
synthetic accounts or, for anybody else, to a folder where it can be looked at. Nobody called
"refused" gets any, and while there is a file called "far" beside that folder, answers take a while.

usage: smtp.py CERT KEY MAILDIR_ROOT OUTGOING_DIR PORT_FILE
"""

import asyncio
import pathlib
import ssl
import sys
import uuid

cert, key, mail, outgoing, port_file = sys.argv[1:]
mail, outgoing = pathlib.Path(mail), pathlib.Path(outgoing)
outgoing.mkdir(parents=True, exist_ok=True)


def deliver(recipient, data):
    name, _, domain = recipient.partition("@")
    box = mail / name / "new"
    target = box if domain == "example.test" and box.parent.is_dir() else outgoing
    target.mkdir(exist_ok=True)
    (target / f"{uuid.uuid4().hex}.smtp").write_bytes(data)


async def serve(reader, writer):
    recipients = []

    def say(line):
        writer.write(line.encode() + b"\r\n")

    say("220 localhost synthetic")
    while line := await reader.readline():
        verb = line.decode(errors="replace").strip()
        word = verb.upper()
        if (outgoing.parent / "far").exists():
            await asyncio.sleep(0.15)
        if word.startswith("EHLO"):
            say("250-localhost\r\n250-8BITMIME\r\n250 AUTH PLAIN LOGIN")
        elif word.startswith("AUTH PLAIN"):
            if len(word.split()) == 2:
                say("334 ")
                await writer.drain()
                await reader.readline()
            say("235 ok")
        elif word.startswith("RCPT TO:<REFUSED@"):
            say("550 5.1.1 nobody here")
        elif word.startswith("RCPT TO:"):
            recipients.append(verb[verb.index("<") + 1 : verb.index(">")])
            say("250 ok")
        elif word == "DATA":
            say("354 go on")
            await writer.drain()
            data = b""
            while (line := await reader.readline()) not in (b".\r\n", b""):
                data += line[1:] if line.startswith(b".") else line
            for recipient in recipients:
                deliver(recipient, data)
            recipients = []
            say("250 kept")
        elif word == "QUIT":
            say("221 bye")
            break
        else:
            say("250 ok")
        await writer.drain()
    writer.close()


async def main():
    context = ssl.create_default_context(ssl.Purpose.CLIENT_AUTH)
    context.load_cert_chain(cert, key)
    server = await asyncio.start_server(serve, "127.0.0.1", 0, ssl=context)
    pathlib.Path(port_file).write_text(str(server.sockets[0].getsockname()[1]))
    await server.serve_forever()


asyncio.run(main())
