"""Signing in with the browser, and signing in again after a restart without it."""

import os
import pathlib
import subprocess

from ui import BUTTON, App, config, folder, key, run, say, wait

ports = folder / "oauth-port"
provider = subprocess.Popen(
    [os.environ["OAUTH_TESTS"], "gui_loopback_server", "--ignored", "--exact", "--nocapture"],
    env={**os.environ, "MAILSTRONAUT_GUI_OAUTH_PORT_FILE": str(ports)}, stdout=(folder / "provider.log").open("w"), stderr=subprocess.STDOUT)
port = wait("the sign-in server", lambda: ports.exists() and ports.read_text())
authority = pathlib.Path("crates/mailstronaut-mail/tests/certs/ca.pem").resolve()
config.write_text(f"""{{
  schemaVersion = 1; managed = true; sync.automatic = false;
  accounts = [{{
    id = "work"; provider = "manual"; address = "work@example.test"; displayName = "Robin Reader"; userName = "work";
    imap = {{ host = "localhost"; port = {port}; security = "tls"; }};
    smtp = {{ host = "localhost"; port = {port}; security = "tls"; }};
    tls.caFiles = [ "{authority}" ];
    auth = {{
      kind = "oauth2"; provider = "custom"; clientId = "synthetic-public-client"; secretRef = "browser";
      authorizationUrl = "https://localhost:{port}/authorize"; tokenUrl = "https://localhost:{port}/token";
      scopes = [ "mail.read" "mail.send" ]; sasl = "xoauth2";
    }};
  }}];
}}""")
before = config.read_text()


def grant():
    name = pathlib.Path("assets/app-id").read_text().strip()
    found = subprocess.run(["secret-tool", "lookup", "application", name, "account", "work", "reference", "browser",
                            "purpose", "oauth-refresh"], stdout=subprocess.PIPE, text=True)
    return found.stdout


logs = []
with App() as app:
    logs.append(app.log)
    assert not grant()
    app.click("Settings", 91)
    app.click("work", 91)
    app.picture("signed-out")
    app.click("Sign in with browser", BUTTON)
    wait("the kept permission", lambda: "SYNTHETIC-PORTAL-REFRESH-ONE" in grant(), 20)
    app.find("Signed in")
    app.picture("signed-in")
    say("the browser is asked once, and the permission goes to the keyring")

with App() as app:
    logs.append(app.log)
    key("ctrl", "r")
    wait("the renewed permission", lambda: "SYNTHETIC-PORTAL-REFRESH-TWO" in grant(), 20)
    say("after a restart it is renewed without the browser")

# It checks for itself what it was asked, and that the browser was opened once.
assert provider.wait(timeout=20) == 0, (folder / "provider.log").read_text()
assert config.read_text() == before
for path in logs:
    assert not any(word in path.read_text() for word in ("SYNTHETIC-PORTAL", "SYNTHETIC-OAUTH-ACCESS")), path
say("nothing of it is in the configuration or in a log")
