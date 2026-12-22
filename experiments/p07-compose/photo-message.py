"""Print a synthetic message as phones write them: text, a photo in it, more text and a PDF."""

import base64
import struct
import zlib

WIDTH, HEIGHT = 2400, 900


def chunk(kind: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def photo() -> bytes:
    rows = bytearray()
    for y in range(HEIGHT):
        rows.append(0)
        for x in range(WIDTH):
            rows += bytes((40 + x * 180 // WIDTH, 90 + y * 120 // HEIGHT, 200))
    header = struct.pack(">IIBBBBB", WIDTH, HEIGHT, 8, 2, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(bytes(rows)))
        + chunk(b"IEND", b"")
    )


def file(kind: str, name: str, disposition: str, data: bytes) -> str:
    return (
        f"--b\nContent-Type: {kind}; name={name}\n"
        f"Content-Disposition: {disposition}; filename={name}\n"
        f"Content-Transfer-Encoding: base64\n\n{base64.encodebytes(data).decode()}"
    )


def text(body: str) -> str:
    return f"--b\nContent-Type: text/plain; charset=utf-8\n\n{body}\n"


print(
    "From: Correspondent <correspondent@example.test>\n"
    "To: reader@example.test\n"
    "Subject: Synthetic forward source\n"
    "Message-ID: <forward-source@example.test>\n"
    "Date: Mon, 02 Nov 2026 10:00:00 +0000\n"
    "MIME-Version: 1.0\n"
    "Content-Type: multipart/mixed; boundary=b\n"
)
print(text("Synthetic forwarded body marker-forward."), end="")
print(file("image/png", "photo.png", "inline", photo()), end="")
print(text("Sent from a synthetic phone."), end="")
print(file("application/pdf", "agenda.pdf", "attachment", b"%PDF-1.4 synthetic"), end="")
print("--b--")
