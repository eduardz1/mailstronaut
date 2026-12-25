"""What stands between the application and its mail server: a line that can be cut or say
something else than the server did, and a second mail program on the same mailbox."""

import asyncio
import imaplib
import os
import pathlib
import re
import ssl
import threading

from ui import config

certificates = pathlib.Path("crates/mailstronaut-mail/tests/certs")
ADDRESS = re.compile(r'(imap = \{ host = "localhost"; port = )(\d+)')
trusting = ssl.create_default_context()
trusting.check_hostname, trusting.verify_mode = False, ssl.CERT_NONE


class Line:
    """Make it before the application starts. `says(line, folder)` may change what the server says,
    with the folder that is selected; `online` is whether there is a network."""

    def __init__(self):
        self.online, self.says, self.open = True, lambda line, folder: line, set()
        self.server = int(ADDRESS.search(config.read_text())[2])
        self.loop, ready = asyncio.new_event_loop(), threading.Event()
        threading.Thread(target=self.run, args=[ready], daemon=True).start()
        assert ready.wait(10)
        config.write_text(ADDRESS.sub(rf"\g<1>{self.port}", config.read_text()))

    def run(self, ready):
        async def start():
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            context.load_cert_chain(certificates / "localhost.pem", certificates / "localhost-key.pem")
            self.listener = await asyncio.start_server(self.serve, "127.0.0.1", 0, ssl=context, limit=2**26)
            self.port = self.listener.sockets[0].getsockname()[1]
            ready.set()

        self.loop.run_until_complete(start())
        self.loop.run_forever()

    async def serve(self, reader, writer):
        if not self.online:
            return writer.transport.abort()
        from_server, to_server = await asyncio.open_connection("127.0.0.1", self.server, ssl=trusting, limit=2**26)
        folder, ends = "", (writer.transport, to_server.transport)
        self.open.add(ends)

        async def asks():
            nonlocal folder
            while line := await reader.readline():
                if chosen := re.match(rb'\S+ SELECT "?([^"\r]*)', line):
                    folder = chosen[1].decode()
                to_server.write(line)

        async def answers():
            while line := await from_server.readline():
                writer.write(self.says(line, folder))

        async def until_closed(way):
            try:
                await way
            except (OSError, asyncio.IncompleteReadError):
                pass
            for end in ends:
                end.abort()

        await asyncio.gather(until_closed(asks()), until_closed(answers()))
        self.open.discard(ends)

    def cut(self):
        self.online = False
        self.loop.call_soon_threadsafe(lambda: [end.abort() for ends in list(self.open) for end in ends])


class Other(imaplib.IMAP4_SSL):
    """Another program, which reaches the server directly."""

    def __init__(self, line, user="work"):
        super().__init__("127.0.0.1", line.server, ssl_context=trusting)
        self.login(user, "SYNTHETIC-DAILY-SECRET-NOT-REAL")

    def ask(self, command, *values):
        kind, answer = command(*values)
        assert kind == "OK", (command, values, answer)
        return answer

    def find(self, folder, subject):
        self.ask(self.select, folder)
        return self.ask(self.uid, "SEARCH", "HEADER", "Subject", f'"{subject}"')[0].split()

    def marks(self, folder, subject):
        found = self.find(folder, subject)
        return [self.ask(self.uid, "FETCH", uid, "(FLAGS)")[0].decode() for uid in found]


def many(folder, subject, count, text="Hello.\n"):
    """Put messages on the server at once, as an import does."""
    (folder / "tmp").mkdir(parents=True, exist_ok=True)
    (folder / "new").mkdir(exist_ok=True)
    for number in range(count):
        name = f"{number:05}.{subject.replace(' ', '-')}"
        (folder / "tmp" / name).write_text(
            f"From: Kim <kim@example.test>\r\nTo: work@example.test\r\nSubject: {subject} {number:04}\r\n"
            f"Message-ID: <{name}@example.test>\r\nContent-Type: text/plain\r\n\r\n{text}"
        )
        os.rename(folder / "tmp" / name, folder / "new" / name)
