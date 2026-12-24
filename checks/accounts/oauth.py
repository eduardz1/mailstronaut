"""An account that signs in with the browser, as at Google: the first time, after a restart, without
a network, and after the permission was withdrawn."""

import base64
import hashlib
import http.server
import json
import os
import pathlib
import re
import signal
import ssl
import subprocess
import threading
import time
import urllib.parse
import urllib.request

from ui import BUTTON, App, Portal, config, deliver, folder, key, say

certificates = pathlib.Path("crates/mailstronaut-mail/tests/certs").resolve()


class Provider:
    """Where the account signs in. Its mail server asks it about every token too."""

    def __init__(self):
        self.asked, self.valid, self.permission, self.challenge, self.count = [], set(), None, None, 0
        self.reachable = True
        self.port = self.serve(ssl.create_default_context(ssl.Purpose.CLIENT_AUTH))
        self.internal = self.serve()

    def serve(self, tls=None):
        provider = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                token = urllib.parse.unquote(self.path.partition("=")[2])
                self.reply(200, {"active": token in provider.valid, "user": "work"})

            def do_POST(self):
                body = self.rfile.read(int(self.headers["Content-Length"])).decode()
                if provider.reachable:
                    self.reply(*provider.token(dict(urllib.parse.parse_qsl(body))))

            def reply(self, status, answer):
                body = json.dumps(answer).encode()
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *_):
                pass

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        if tls:
            tls.load_cert_chain(certificates / "localhost.pem", certificates / "localhost-key.pem")
            server.socket = tls.wrap_socket(server.socket, server_side=True)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        return server.server_address[1]

    def token(self, request):
        self.asked.append(request["grant_type"])
        assert request["client_id"] == "synthetic-public-client"
        if request["grant_type"] == "authorization_code":
            proof = base64.urlsafe_b64encode(hashlib.sha256(request["code_verifier"].encode()).digest())
            assert request["code"] == "SYNTHETIC-CODE" and proof.decode().rstrip("=") == self.challenge
        elif request["refresh_token"] != self.permission:
            return 400, {"error": "invalid_grant"}
        self.count += 1
        self.permission, access = f"SYNTHETIC-REFRESH-{self.count}", f"SYNTHETIC-ACCESS-{self.count}"
        self.valid = {access}
        # The application renews a token a minute early, so this one is good for one second.
        return 200, {"access_token": access, "token_type": "Bearer", "expires_in": 61, "refresh_token": self.permission}

    def withdraw(self):
        self.valid, self.permission = set(), None

    def agree(self, address):
        """What the browser does once the user agreed."""
        asked = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(address).query))
        assert asked["client_id"] == "synthetic-public-client" and asked["code_challenge_method"] == "S256"
        self.challenge = asked["code_challenge"]
        answer = urllib.parse.urlencode({"code": "SYNTHETIC-CODE", "state": asked["state"]})
        assert urllib.request.urlopen(f"{asked['redirect_uri']}?{answer}", timeout=10).status == 200


provider, portal, logs = Provider(), Portal(), []

# The same mail server, which now takes tokens for this account.
dovecot = pathlib.Path(os.environ["dovecot_root"]) / "dovecot.conf"
with dovecot.open("a") as file:
    file.write(f"""
auth_mechanisms = xoauth2
oauth2 {{
  introspection_mode = get
  introspection_url = http://127.0.0.1:{provider.internal}/introspect?token=
  username_attribute = user
}}
passdb oauth2 {{
}}
""")
running = re.search(r"^base_dir = (.*)$", dovecot.read_text(), re.M)[1]
os.kill(int(pathlib.Path(running, "master.pid").read_text()), signal.SIGHUP)

imap = re.search(r"imap = \{[^}]*port = (\d+)", config.read_text())[1]
config.write_text(f"""{{
  schemaVersion = 1; managed = true;
  accounts = [{{
    id = "work"; provider = "manual"; address = "work@example.test"; displayName = "Robin Reader"; userName = "work";
    imap = {{ host = "localhost"; port = {imap}; security = "tls"; }};
    smtp = {{ host = "localhost"; port = {imap}; security = "tls"; }};
    tls.caFiles = [ "{certificates}/ca.pem" ];
    auth = {{
      kind = "oauth2"; provider = "custom"; clientId = "synthetic-public-client"; secretRef = "browser";
      authorizationUrl = "https://localhost:{provider.port}/authorize"; tokenUrl = "https://localhost:{provider.port}/token";
      scopes = [ "mail.read" "mail.send" ]; sasl = "xoauth2";
    }};
  }}];
}}""")
before = config.read_text()


def sign_in(app):
    """From the warning over the list to the browser and back."""
    app.click("Sign in to", BUTTON)
    app.find("Sign in with browser", BUTTON)
    app.picture(f"signed-out-{len(portal.requests())}")
    request = portal.choose(pathlib.Path("/"), lambda: app.click("Sign in with browser", BUTTON))
    provider.agree(request["uri"])
    app.find("Signed in")
    app.click("Back to mail")


def arrives(app, subject, seconds=20):
    app.find(subject, seconds=seconds)


with App() as app:
    logs.append(app.log)
    sign_in(app)
    arrives(app, "Réunion décalée")
    # A slow computer needs longer than the first token is good for, and then renews it.
    assert provider.asked[0] == "authorization_code" and provider.asked.count("authorization_code") == 1
    say("the warning leads to the browser, and then the mail arrives")

with App() as app:
    logs.append(app.log)
    deliver("work", "Ada <ada@example.test>", "After the restart", "Hello")
    arrives(app, "After the restart")
    assert "refresh_token" in provider.asked and provider.asked.count("authorization_code") == 1
    say("after a restart the permission is renewed without the browser")

    # The network goes away, and with it the connection that waits for new mail.
    provider.reachable = False
    subprocess.run(["doveadm", "-c", dovecot, "kick", "work"], check=True, stdout=subprocess.DEVNULL)
    time.sleep(1.5)
    key("ctrl", "r")
    app.find("could not be reached. Trying again in")
    app.picture("unreachable")
    deliver("work", "Ada <ada@example.test>", "Back online", "Hello")
    provider.reachable = True
    # Nobody presses anything.
    arrives(app, "Back online", 40)
    app.gone("could not be reached")
    say("a sign-in server that cannot be reached is tried again by itself")

    provider.withdraw()
    key("ctrl", "r")
    app.find("needs you to sign in")
    app.picture("withdrawn")
    deliver("work", "Ada <ada@example.test>", "With a new permission", "Hello")
    asked = len(provider.asked)
    key("ctrl", "r")
    app.find("needs you to sign in")
    assert len(provider.asked) == asked, "a permission that is gone was used again"
    sign_in(app)
    arrives(app, "With a new permission")
    app.gone("needs you to sign in")
    say("a withdrawn permission is not used again, and signing in once more is enough")

assert config.read_text() == before
stored = [path for path in folder.parent.rglob("*") if path.is_file() and path != dovecot and "dovecot" not in path.parts]
for path in [*logs, *stored]:
    assert b"SYNTHETIC-ACCESS" not in (text := path.read_bytes()) and b"SYNTHETIC-REFRESH" not in text, path
say("no token is readable in a file or a log")
