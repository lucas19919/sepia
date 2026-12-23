"""The shakedown stack: Sepia on this machine against local stand-ins for the systems it talks to, needing no
account or key. compose.yaml beside this says what runs where, and docs/shakedown.md how to try it by hand.

    py -3 deploy/shakedown/shakedown.py up      # the stack, then Sepia, until Ctrl-C; the stack stays up
    py -3 deploy/shakedown/shakedown.py check   # from nothing, every path run end to end, then all of it taken down
    py -3 deploy/shakedown/shakedown.py down    # the stack and its volumes taken down
    py -3 deploy/shakedown/shakedown.py mail "Where is my order?"   # the customer writes to the firm's mailbox
    py -3 deploy/shakedown/shakedown.py inbox   # the subjects in the customer's inbox, newest last

`up.sh`, `check.sh` and `down.sh` run these. The values the stack needs (the store's and mailboxes' passwords, Stalwart's
admin secret, Dex's person and client secret, and the key Sepia seals logins with) are made at random the first time
in data/shakedown/values.env, which git ignores, and are never printed. Sepia runs from this checkout's debug build,
on http://127.0.0.1:55466, with SEPIA_ALLOW_LOCAL_SERVICES=1, the switch that lets its connectors reach a server on this
machine; nothing else is loosened. Its log and the outbox's are in data/shakedown/.

`check` runs, against a new empty workspace:

1. Stripe: CRM and Subscriptions installed, its `billing` source read from stripe-mock, and its customers, invoices and
   subscriptions synced. A key that isn't a test key is refused by Connect and by the connector.
2. Mail: Email installed, the firm's Stalwart mailbox given in Settings' Mailbox sheet and found to speak JMAP, a
   message sent to it from the second mailbox kept as a thread, and a reply run as Email's `send_reply`, sent by the
   outbox when its two minutes are up, and read in the second mailbox. Sepia's IMAP and SMTP connector signs in to the
   same server too.
3. Sign-in: Dex set up in Settings' sign-in, a person made with a role and linked to Dex's person, and signed in
   through Dex in Edge, with Playwright.
4. Nothing the stack was given shows in Sepia's logs or its audit log.

SHAKEDOWN_STRIPE=real starts Sepia without the stand-in's login, so a Stripe test key given in Build's Connect is used.
"""

import base64
import json
import os
import re
import secrets
import shutil
import signal
import smtplib
import imaplib
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from email.message import EmailMessage
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
STATE = REPO / "data" / "shakedown"
VALUES = STATE / "values.env"
MODEL = STATE / "model"
PROJECT = "sepia-shakedown"
WINDOWS = os.name == "nt"

STORE_PORT, SMTP_PORT, IMAP_PORT, JMAP_PORT, STRIPE_PORT, DEX_PORT, SEPIA_PORT = 55460, 55461, 55462, 55463, 55464, 55465, 55466
SEPIA = f"http://127.0.0.1:{SEPIA_PORT}"
STALWART = f"http://127.0.0.1:{JMAP_PORT}"
ISSUER = f"http://127.0.0.1:{DEX_PORT}/dex"
DOMAIN = "shakedown.example.com"
FIRM = f"hello@{DOMAIN}"
CUSTOMER = f"customer@{DOMAIN}"
DEX_PERSON = f"ada@{DOMAIN}"
DEX_CLIENT = "sepia-shakedown"
ADMIN = "shakedown"


def say(line: str):
    print(line, flush=True)


class Failed(Exception):
    pass


# The values file

def values() -> dict:
    """The stack's values, made at random the first time. Each is a test value for this machine's stack alone."""
    if not VALUES.exists():
        try:
            import bcrypt
        except ImportError:
            raise Failed("Dex keeps its person's password as a bcrypt hash: install the connectors' packages first, `py -3 -m pip install -r connectors/requirements.txt`") from None
        STATE.mkdir(parents=True, exist_ok=True)
        dex = secrets.token_urlsafe(15)
        made = {
            "SHAKEDOWN_STORE_PASSWORD": secrets.token_urlsafe(18),
            "SHAKEDOWN_STALWART_ADMIN": secrets.token_urlsafe(18),
            "SHAKEDOWN_FIRM_PASSWORD": secrets.token_urlsafe(15),
            "SHAKEDOWN_CUSTOMER_PASSWORD": secrets.token_urlsafe(15),
            "SHAKEDOWN_DEX_PASSWORD": dex,
            "SHAKEDOWN_DEX_HASH": bcrypt.hashpw(dex.encode(), bcrypt.gensalt(10)).decode(),
            "SHAKEDOWN_DEX_SECRET": secrets.token_urlsafe(24),
            "SHAKEDOWN_STRIPE_KEY": "sk_test_" + secrets.token_hex(12),
            "SHAKEDOWN_ADMIN_PASSWORD": secrets.token_urlsafe(15),
            "SEPIA_SECRETS_KEY": secrets.token_hex(32),
        }
        # Single quotes, so compose reads a bcrypt hash's `$` as it is.
        VALUES.write_text("".join(f"{k}='{v}'\n" for k, v in made.items()), encoding="utf-8")
        if not WINDOWS:
            VALUES.chmod(0o600)
        say(f"made the stack's values in {VALUES.relative_to(REPO)}")
    return dict(re.findall(r"^(\w+)='(.*)'$", VALUES.read_text(encoding="utf-8"), re.M))


# The stack

def compose(*args: str, check: bool = True, quiet: bool = False) -> subprocess.CompletedProcess:
    command = ["docker", "compose", "-p", PROJECT, "--env-file", str(VALUES), "-f", str(HERE / "compose.yaml"), *args]
    done = subprocess.run(command, cwd=REPO, capture_output=quiet, text=True)
    if check and done.returncode != 0:
        raise Failed(f"`docker compose {' '.join(args)}` failed. Is Docker running? `docker compose -p {PROJECT} logs` says more.")
    return done


def http(method: str, url: str, body=None, headers: dict | None = None, timeout: int = 30) -> tuple[int, dict, dict]:
    """A request, and its status, its JSON (or {}) and its headers. Nothing is followed."""
    data = None if body is None else (body if isinstance(body, bytes) else json.dumps(body).encode())
    request = urllib.request.Request(url, method=method, data=data, headers=headers or {})

    class Stay(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, *a, **k):
            return None

    opener = urllib.request.build_opener(Stay)
    try:
        with opener.open(request, timeout=timeout) as reply:
            status, raw, got = reply.status, reply.read(), reply.headers
    except urllib.error.HTTPError as e:
        status, raw, got = e.code, e.read(), e.headers
    try:
        parsed = json.loads(raw or b"{}")
    except ValueError:
        parsed = {}
    return status, parsed if isinstance(parsed, dict) else {"items": parsed}, got


def until(what: str, seconds: int, ready, every: float = 2.0):
    """Waits for `ready()` to give something, and gives it."""
    end = time.monotonic() + seconds
    last = None
    while time.monotonic() < end:
        try:
            got = ready()
            if got:
                return got
        except (OSError, urllib.error.URLError, smtplib.SMTPException, imaplib.IMAP4.error) as e:
            last = type(e).__name__
        time.sleep(every)
    raise Failed(f"{what} didn't happen within {seconds} seconds" + (f" (last: {last})" if last else ""))


def stalwart(v: dict, method: str, path: str, body=None) -> dict:
    auth = "Basic " + base64.b64encode(f"admin:{v['SHAKEDOWN_STALWART_ADMIN']}".encode()).decode()
    status, answer, _ = http(method, STALWART + path, body, {"Authorization": auth, "Content-Type": "application/json"})
    if status != 200:
        raise Failed(f"Stalwart's management API answered {status} to {method} {path}")
    return answer


def identity(address: str, password: str, name: str):
    """Gives a mailbox an identity of its own address, which a JMAP client sends as. Stalwart makes a mailbox without
    one, as a firm's mail admin would find too, and Sepia refuses to send as an address the account has no identity for."""
    auth = {"Authorization": "Basic " + base64.b64encode(f"{address}:{password}".encode()).decode(), "Content-Type": "application/json"}
    status, session, _ = http("GET", STALWART + "/.well-known/jmap", headers=auth)
    if status != 200:
        raise Failed(f"{address} can't sign in to Stalwart's JMAP ({status})")
    account = session["primaryAccounts"]["urn:ietf:params:jmap:submission"]
    using = ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:submission"]
    _, got, _ = http("POST", session["apiUrl"], {"using": using, "methodCalls": [["Identity/get", {"accountId": account}, "0"]]}, auth)
    if any(i.get("email") == address for i in got["methodResponses"][0][1].get("list", [])):
        return
    _, made, _ = http("POST", session["apiUrl"], {"using": using, "methodCalls": [["Identity/set", {"accountId": account, "create": {"me": {"name": name, "email": address}}}, "0"]]}, auth)
    if "me" not in (made["methodResponses"][0][1].get("created") or {}):
        raise Failed(f"Stalwart wouldn't give {address} an identity: {json.dumps(made['methodResponses'][0][1].get('notCreated'))}")


def stack_up(v: dict):
    say("starting the stack (sepia-shakedown): the store, Stalwart, stripe-mock and Dex")
    compose("up", "-d", "--wait")
    until("Stalwart answering", 90, lambda: http("GET", STALWART + "/.well-known/jmap")[0] == 401)
    until("Dex answering", 60, lambda: http("GET", ISSUER + "/.well-known/openid-configuration")[0] == 200)
    until("stripe-mock answering", 60, lambda: http("GET", f"http://127.0.0.1:{STRIPE_PORT}/v1/customers", headers={"Authorization": f"Bearer {v['SHAKEDOWN_STRIPE_KEY']}"})[0] == 200)
    # The domain and its two mailboxes, each signing in with its address. Made again, they're already there.
    stalwart(v, "POST", "/api/principal", {"type": "domain", "name": DOMAIN})
    for address, key in ((FIRM, "SHAKEDOWN_FIRM_PASSWORD"), (CUSTOMER, "SHAKEDOWN_CUSTOMER_PASSWORD")):
        stalwart(v, "POST", "/api/principal", {"type": "individual", "name": address, "secrets": [v[key]], "emails": [address], "roles": ["user"]})
    found = stalwart(v, "GET", "/api/principal?types=individual")
    names = sorted(p.get("name") for p in (found.get("data") or {}).get("items", []))
    if FIRM not in names or CUSTOMER not in names:
        raise Failed(f"Stalwart's mailboxes aren't there: it has {names}")
    identity(FIRM, v["SHAKEDOWN_FIRM_PASSWORD"], "The firm")
    identity(CUSTOMER, v["SHAKEDOWN_CUSTOMER_PASSWORD"], "A customer")
    say(f"ok   the stack is up: mail for {DOMAIN} ({FIRM}, {CUSTOMER}), stripe-mock, and Dex at {ISSUER}")


def stack_down():
    if VALUES.exists():
        say("taking the stack down, with its volumes")
        compose("down", "-v", "--remove-orphans", check=False)


# Sepia

def python_command() -> str:
    return os.environ.get("SEPIA_PYTHON") or ("py -3" if WINDOWS else "python3")


def program(name: str) -> Path:
    target = Path(os.environ.get("CARGO_TARGET_DIR") or REPO / "target")
    return target / "debug" / (name + (".exe" if WINDOWS else ""))


def build():
    if os.environ.get("SHAKEDOWN_SKIP_BUILD") != "1":
        say("building Sepia's engine and worker (cargo build -p sepia-http -p sepia-worker)")
        if subprocess.run(["cargo", "build", "-q", "-p", "sepia-http", "-p", "sepia-worker"], cwd=REPO).returncode != 0:
            raise Failed("cargo build failed; fix what it says, then run this again")
    if not (REPO / "app" / "dist" / "index.html").exists():
        npm = "npm.cmd" if WINDOWS else "npm"
        say("building the app (npm ci --offline, npm run build, in app/)")
        for args in (["ci", "--offline"], ["run", "build"]):
            if subprocess.run([npm, *args], cwd=REPO / "app").returncode != 0:
                raise Failed(f"`npm {' '.join(args)}` failed in app/; run it there to see why")


def sepia_env(v: dict) -> dict:
    env = dict(os.environ)
    env.update({
        "SEPIA_STORE": f"host=127.0.0.1 port={STORE_PORT} user=sepia password={v['SHAKEDOWN_STORE_PASSWORD']} dbname=sepia",
        "SEPIA_SECRETS_KEY": v["SEPIA_SECRETS_KEY"],
        # The switch that lets a connector reach a server on this machine. It's off unless set, and SEPIA_PROD refuses it.
        "SEPIA_ALLOW_LOCAL_SERVICES": "1",
    })
    env.pop("SEPIA_PROD", None)
    if os.environ.get("SHAKEDOWN_STRIPE", "mock") != "real":
        # Subscriptions' billing system is the stand-in. Connect only takes a key, which always goes to Stripe itself,
        # so the stand-in's address comes this way, as any source's login may. The connector takes plain http only for
        # this machine, and only a test key.
        env["SEPIA_SOURCE_BILLING_DSN"] = f"http://127.0.0.1:{STRIPE_PORT}?key={v['SHAKEDOWN_STRIPE_KEY']}"
    else:
        env.pop("SEPIA_SOURCE_BILLING_DSN", None)
    return env


class Sepia:
    """The engine and the outbox, as deploy/prod/run.sh runs them, from this checkout."""

    def __init__(self, v: dict):
        self.v = v
        self.engine = self.outbox = None
        self.engine_log = STATE / "engine.log"
        self.outbox_log = STATE / "outbox.log"

    def start(self):
        STATE.mkdir(parents=True, exist_ok=True)
        env = sepia_env(self.v)
        python = python_command()
        say(f"starting Sepia on {SEPIA} (its log: data/shakedown/engine.log)")
        self.engine = subprocess.Popen(
            [str(program("sepia-engine")), "http", str(MODEL), "--host", "127.0.0.1", "--port", str(SEPIA_PORT), "--app", str(REPO / "app" / "dist"), "--no-sql", "--python", python],
            cwd=REPO, env=env, stdout=open(self.engine_log, "ab"), stderr=subprocess.STDOUT,
        )
        until("Sepia answering", 120, lambda: self._alive() and http("GET", SEPIA + "/api/first-run")[0] == 200, every=1)
        self.outbox = subprocess.Popen(
            [str(program("sepia-worker")), "outbox", str(MODEL), "--store", env["SEPIA_STORE"], "--python", python],
            cwd=REPO, env=env, stdout=open(self.outbox_log, "ab"), stderr=subprocess.STDOUT,
        )
        say("ok   Sepia answers, with the outbox beside it (its log: data/shakedown/outbox.log)")

    def _alive(self) -> bool:
        if self.engine.poll() is not None:
            raise Failed(f"Sepia stopped as it started; data/shakedown/engine.log says why")
        return True

    def code(self) -> str:
        """The one-time code for the first admin, from the log, never printed."""
        found = re.findall(r"^\s+([A-Z0-9]{4}(?:-[A-Z0-9]{4}){3})\s*$", self.engine_log.read_text(encoding="utf-8", errors="replace"), re.M)
        if not found:
            raise Failed("Sepia's log has no one-time code: was the workspace made before? `down.sh` starts again")
        return found[-1]

    def stop(self):
        for process in (self.outbox, self.engine):
            if process and process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    process.kill()


class Session:
    """Sepia's API as its own screens call it: signed in with a cookie, saying it's Sepia's screen."""

    def __init__(self):
        self.cookie = None

    def call(self, method: str, path: str, body=None, ok_errors: tuple = ()) -> dict:
        headers = {"Content-Type": "application/json", "X-Sepia": "1"}
        if self.cookie:
            headers["Cookie"] = self.cookie
        status, answer, got = http(method, SEPIA + path, {} if body is None and method == "POST" else body, headers, timeout=180)
        for line in got.get_all("Set-Cookie") or []:
            pair = line.split(";", 1)[0]
            if pair.startswith("sepia") and not pair.endswith("="):
                self.cookie = pair
        error = answer.get("error")
        if (status >= 400 or error) and error not in ok_errors:
            raise Failed(f"{method} {path} answered {status}: {error or ''} {answer.get('message', '')}".strip())
        return answer

    def tool(self, name: str, args: dict, ok_errors: tuple = ()) -> dict:
        return self.call("POST", f"/tools/{name}", args, ok_errors)


# The checks

def install(s: Session, app: str):
    made = s.call("POST", "/api/manager/onboardings", {"install_app": app, "publish": True})
    published = made.get("published") or {}
    if not published.get("version"):
        raise Failed(f"installing {app} didn't publish: {published.get('message') or published.get('error') or made}")
    return published["version"]


def rows(answer: dict) -> list:
    for key in ("rows", "records", "objects", "items"):
        if isinstance(answer.get(key), list):
            return answer[key]
    return []


def count(s: Session, type_name: str) -> int:
    answer = s.tool("query", {"type": type_name, "limit": 50})
    for key in ("total", "count"):
        if isinstance(answer.get(key), int):
            return answer[key]
    return len(rows(answer))


def last_run(s: Session) -> dict:
    runs = s.call("GET", "/api/manager/pipeline").get("runs") or []
    return runs[0] if runs else {}


def synced(s: Session, before: int) -> dict:
    """Waits for the run the manager started after run `before` to finish, and gives it."""
    def finished():
        run = last_run(s)
        return run if (run.get("run") or 0) > before and run.get("finished_at") else None
    return until("the sync finishing", 300, finished, every=3)


def check_stripe(s: Session, v: dict):
    install(s, "subscriptions")
    say("ok   Subscriptions installed: its billing source reads stripe-mock")
    before = last_run(s).get("run") or 0
    s.call("POST", "/api/manager/sync")
    run = synced(s, before)
    if not run.get("ok"):
        raise Failed(f"the sync didn't finish: {json.dumps(run.get('result'))[:300]}")
    found = {name: count(s, name) for name in ("BillingCustomer", "BillingInvoice", "Subscription")}
    if not all(found.values()):
        raise Failed(f"the sync read nothing of some: {found}")
    say(f"ok   Stripe synced from stripe-mock: {found['BillingCustomer']} customers, {found['BillingInvoice']} invoices, {found['Subscription']} subscriptions")
    # A key that isn't a test key is refused before anything is sent, by Connect and by the connector itself. Connect is
    # given it for a source of its own, since billing's login is the stand-in's, set where Sepia runs, which wins.
    refused = s.call("POST", "/api/manager/sources/login", {"name": "stripe_live", "connector": "stripe", "login": {"key": "sk_live_" + secrets.token_hex(8)}}, ok_errors=("needs_test_key",))
    if refused.get("error") != "needs_test_key" or refused.get("sealed"):
        raise Failed(f"Connect took a key that isn't a test key: {refused}")
    probe = subprocess.run(
        [*python_command().split(), "-m", "sepia_connectors", "probe", "--connector", "stripe", "--dsn-env", "SHAKEDOWN_PROBE_DSN"],
        cwd=REPO / "connectors", env={**sepia_env(v), "SHAKEDOWN_PROBE_DSN": f"http://127.0.0.1:{STRIPE_PORT}?key=sk_live_{secrets.token_hex(8)}"}, capture_output=True, text=True,
    )
    if probe.returncode == 0 and '"ok": true' in probe.stdout:
        raise Failed("the Stripe connector read with a key that isn't a test key")
    say("ok   a key that isn't a test key is refused, by Connect and by the connector")


def send_as_customer(v: dict, subject: str, text: str):
    message = EmailMessage()
    message["From"], message["To"], message["Subject"] = CUSTOMER, FIRM, subject
    message.set_content(text)
    with smtplib.SMTP("127.0.0.1", SMTP_PORT, timeout=20) as smtp:
        smtp.login(CUSTOMER, v["SHAKEDOWN_CUSTOMER_PASSWORD"])
        smtp.send_message(message)


def customer_inbox(v: dict) -> list[str]:
    """The subjects in the customer's inbox, oldest first."""
    imap = imaplib.IMAP4("127.0.0.1", IMAP_PORT, timeout=20)
    try:
        imap.login(CUSTOMER, v["SHAKEDOWN_CUSTOMER_PASSWORD"])
        imap.select("INBOX", readonly=True)
        _, found = imap.search(None, "ALL")
        subjects = []
        for number in (found[0] or b"").split():
            _, data = imap.fetch(number, "(BODY.PEEK[HEADER.FIELDS (SUBJECT)])")
            header = data[0][1].decode(errors="replace") if data and isinstance(data[0], tuple) else ""
            subjects.append(header.replace("\r\n", " ").replace("Subject:", "").strip())
        return subjects
    finally:
        try:
            imap.logout()
        except Exception:
            pass


def customer_has(v: dict, subject: str) -> bool:
    imap = imaplib.IMAP4("127.0.0.1", IMAP_PORT, timeout=20)
    try:
        imap.login(CUSTOMER, v["SHAKEDOWN_CUSTOMER_PASSWORD"])
        imap.select("INBOX", readonly=True)
        status, found = imap.search(None, "SUBJECT", f'"{subject}"')
        return status == "OK" and bool(found and found[0].split())
    finally:
        try:
            imap.logout()
        except Exception:
            pass


def check_mail(s: Session, v: dict):
    install(s, "email")
    on = s.call("POST", "/api/setups", {"do": "turn_on", "setup": "mailbox", "fields": {"address": FIRM, "password": v["SHAKEDOWN_FIRM_PASSWORD"], "server": f"127.0.0.1:{JMAP_PORT}"}})
    if on.get("on") != "mailbox":
        raise Failed(f"the mailbox wasn't turned on: {on}")
    state = s.call("GET", "/api/setups")
    if (state.get("mailbox") or {}).get("kind") not in (None, "jmap") and "JMAP" not in json.dumps(state.get("mailbox")):
        raise Failed(f"the mailbox isn't read over JMAP: {state.get('mailbox')}")
    say(f"ok   Email installed, and its mailbox {FIRM} found to speak JMAP and sealed ({on.get('line')})")

    # Sepia's IMAP and SMTP connector signs in to the same server, as a firm whose server doesn't speak JMAP would.
    login = f"smtp://{urllib.parse.quote(FIRM, safe='')}:{urllib.parse.quote(v['SHAKEDOWN_FIRM_PASSWORD'], safe='')}@127.0.0.1:{SMTP_PORT}?security=none&from={urllib.parse.quote(FIRM, safe='')}&imap={IMAP_PORT}&imap_security=none"
    profile = str(MODEL / "connectors" / "mailbox.yaml")
    for verb in (["probe"], ["read_changes", "--after", "2026-01-01"]):
        ran = subprocess.run(
            [*python_command().split(), "-m", "sepia_connectors", verb[0], "--connector", "mail", "--dsn-env", "SHAKEDOWN_PROBE_DSN", "--profile", profile, *verb[1:]],
            cwd=REPO / "connectors", env={**sepia_env(v), "SHAKEDOWN_PROBE_DSN": login}, capture_output=True, text=True,
        )
        try:
            answered = json.loads(ran.stdout.strip().splitlines()[-1])
        except (ValueError, IndexError):
            answered = {}
        if answered.get("ok") is not True:
            raise Failed(f"Sepia's IMAP and SMTP connector failed at {verb[0]}: {answered.get('error') or ran.stderr.strip()[-200:]}")
    say("ok   Sepia's IMAP and SMTP connector signs in to the same mailbox over SMTP, and reads it over IMAP")

    subject = f"Order {secrets.randbelow(90000) + 10000} from the shakedown"
    send_as_customer(v, subject, "Hello, where is my order? It was due on Friday.")
    say(f"ok   {CUSTOMER} sent \"{subject}\" to {FIRM}")

    def thread():
        found = rows(s.tool("query", {"type": "Email", "limit": 50}))
        for row in found:
            text = json.dumps(row)
            if subject in text:
                return row
        return None

    row = until("the message being kept as a thread", 120, thread, every=5)
    object_id = row.get("object") or (f"Email/{row['id']}" if "id" in row else None) or (f"Email/{row['_id']}" if "_id" in row else None)
    if not object_id:
        raise Failed(f"the thread has no id: {row}")
    say(f"ok   the outbox read it over JMAP and kept it as a thread ({object_id})")

    ran = s.tool("run_action", {"object": object_id, "action": "send_reply", "params": {"text": "Thanks for writing. It leaves the warehouse tomorrow."}, "reason": "Answering the customer, in the shakedown.", "key": "shakedown-" + secrets.token_hex(6)})
    if ran.get("state") not in ("scheduled", "done", "pending"):
        raise Failed(f"the reply didn't run: {ran.get('state')} {ran.get('message') or ''}")
    say(f"ok   the reply ran as send_reply ({ran.get('state')}); it leaves once its two minutes to stop it are up")

    until("the reply arriving in " + CUSTOMER, 300, lambda: customer_has(v, "Re: " + subject), every=10)
    say(f"ok   the reply went through the outbox and arrived in {CUSTOMER}'s inbox")


def check_sign_in(s: Session, v: dict):
    on = s.call("POST", "/api/setups", {"do": "turn_on", "setup": "oidc", "origin": SEPIA, "fields": {"issuer": ISSUER, "client_id": DEX_CLIENT, "client_secret": v["SHAKEDOWN_DEX_SECRET"]}})
    if on.get("on") != "oidc":
        raise Failed(f"sign-in with Dex wasn't turned on: {on}")
    say(f"ok   sign-in with Dex set up in Settings, its client secret sealed ({on.get('line')})")
    settings = s.call("GET", "/api/settings")
    levels = settings.get("levels") or []
    level = levels[0] if levels else "public"
    role = "shakedown"
    if not any(r.get("id") == role for r in settings.get("roles") or []):
        s.call("POST", "/api/settings", {"do": "add_role", "id": role, "name": "Shakedown", "spaces": ["home", "decisions", "explore"]})
    s.call("POST", "/api/settings", {"do": "add_person", "id": "ada", "level": level})
    s.call("POST", "/api/settings", {"do": "change_account", "id": "ada", "role": role, "external_id": DEX_PERSON})
    say(f"ok   ada made with the role {role}, cleared for {level}, and linked to {DEX_PERSON} at Dex")

    node = "node.exe" if WINDOWS else "node"
    signed = subprocess.run(
        [node, str(HERE / "signin.cjs")], cwd=REPO, capture_output=True, text=True, timeout=600,
        env={**os.environ, "SHAKEDOWN_SEPIA": SEPIA, "SHAKEDOWN_DEX_LOGIN": DEX_PERSON, "SHAKEDOWN_DEX_PASSWORD": v["SHAKEDOWN_DEX_PASSWORD"]},
    )
    said = signed.stdout.strip().splitlines()[-1] if signed.stdout.strip() else ""
    try:
        me = json.loads(said)
    except ValueError:
        raise Failed(f"signing in through Dex in Edge failed: {said[-300:]} {signed.stderr.strip()[-300:]}") from None
    if me.get("id") != "ada" or (me.get("role") or {}).get("id") != role:
        raise Failed(f"signed in through Dex, but not as ada with her role: {me}")
    say(f"ok   signed in through Dex in Edge as ada, with the role {role}")


def check_nothing_leaked(v: dict):
    """No value the stack was given is in Sepia's logs or its audit log."""
    told = {k: val for k, val in v.items() if k != "SHAKEDOWN_DEX_HASH"}
    logs = "".join(p.read_text(encoding="utf-8", errors="replace") for p in (STATE / "engine.log", STATE / "outbox.log") if p.exists())
    audit = compose("exec", "-T", "store", "psql", "-U", "sepia", "-d", "sepia", "-qAtc", "SELECT coalesce(string_agg(args::text, ' '), '') FROM sepia.audit", quiet=True).stdout
    for where, text in (("Sepia's logs", logs), ("the audit log", audit)):
        found = [k for k, val in told.items() if val and val in text]
        if found:
            raise Failed(f"{where} hold {', '.join(found)}")
    if not audit.strip():
        raise Failed("the audit log is empty, so it couldn't be checked")
    say("ok   no password, key or secret the stack was given is in Sepia's logs or its audit log")


def check():
    v = values()
    say("starting from nothing: the stack's volumes and Sepia's model and logs go")
    stack_down()
    shutil.rmtree(MODEL, ignore_errors=True)
    for log in ("engine.log", "outbox.log"):
        (STATE / log).unlink(missing_ok=True)
    build()
    sepia = Sepia(v)
    failed = None
    try:
        stack_up(v)
        sepia.start()
        s = Session()
        s.call("POST", "/api/first-run", {"code": sepia.code(), "name": ADMIN, "password": v["SHAKEDOWN_ADMIN_PASSWORD"]})
        say(f"ok   the first admin, {ADMIN}, made with the one-time code from the log")
        install(s, "crm")
        say("ok   CRM installed, which Email and Subscriptions need")
        check_stripe(s, v)
        check_mail(s, v)
        check_sign_in(s, v)
        check_nothing_leaked(v)
    except Failed as e:
        failed = str(e)
    finally:
        sepia.stop()
        if os.environ.get("SHAKEDOWN_KEEP") == "1":
            say("the stack is left up (SHAKEDOWN_KEEP=1); `sh deploy/shakedown/down.sh` takes it down")
        else:
            stack_down()
    if failed:
        say(f"FAILED  {failed}")
        return 1
    say("the shakedown passed: mail, Stripe and sign-in, end to end")
    return 0


def up():
    v = values()
    build()
    stack_up(v)
    sepia = Sepia(v)
    sepia.start()
    fresh = http("GET", SEPIA + "/api/first-run")[1].get("first_admin")
    say("")
    say(f"Sepia is on {SEPIA}. docs/shakedown.md says what to try.")
    if fresh:
        say("Make the first admin there with the one-time code in data/shakedown/engine.log.")
    say(f"The mailboxes' and Dex's passwords, and Dex's client secret, are in {VALUES.relative_to(REPO)}.")
    if os.environ.get("SHAKEDOWN_STRIPE", "mock") == "real":
        say("Stripe: give a test key in Build's Connect; the stand-in isn't used.")
    say("Ctrl-C stops Sepia; the stack stays up until down.sh.")
    try:
        while sepia.engine.poll() is None:
            time.sleep(1)
        say("Sepia stopped; data/shakedown/engine.log says why")
    except KeyboardInterrupt:
        pass
    finally:
        sepia.stop()
    return 0


def main(argv: list[str]) -> int:
    what = argv[1] if len(argv) > 1 else ""
    try:
        if what == "check":
            return check()
        if what == "up":
            return up()
        if what == "mail" and len(argv) > 2:
            send_as_customer(values(), argv[2], argv[3] if len(argv) > 3 else "Sent from the shakedown.")
            say(f"{CUSTOMER} sent \"{argv[2]}\" to {FIRM}")
            return 0
        if what == "inbox":
            for subject in customer_inbox(values()):
                say(subject)
            return 0
        if what == "down":
            stack_down()
            shutil.rmtree(MODEL, ignore_errors=True)
            return 0
    except Failed as e:
        say(f"FAILED  {e}")
        return 1
    say(__doc__.split("\n\n")[1])
    return 2


if __name__ == "__main__":
    # Stopped, it stops Sepia as Ctrl-C does, on its way out.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(130))
    sys.exit(main(sys.argv))
