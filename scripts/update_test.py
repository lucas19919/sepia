"""Updates a whole install of an older release to a new image, and checks that nothing in it was lost.

    py -3 scripts/update_test.py --to sepia:local               # from the latest release's image
    py -3 scripts/update_test.py --from v0.1.0 --to sepia:local

It starts the older release as its own `compose.yaml` does, with the unseen sample, in a Docker project of its own on
port 8095. It then uses it as people would: a first admin and a colleague, a note, a saved view, a document, an app and a
record in it, a model's key, a reminder approved and one waiting. It then does what docs/operations.md says to update:
the new `compose.yaml` and the new image, on the same data. Everything has to be there, and still work.

It needs Docker, the older release's tag, whose image it downloads if it isn't here, and the new image. It makes up its
passwords, and mail and the model are stand-ins in the container. It deletes its own Docker project at the end, unless
it's given --keep. GitHub runs it before a release is pushed, and when a change touches the setup or the store.
"""

import argparse
import http.cookiejar
import json
import os
import re
import secrets
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PROJECT = "sepia-update-test"
IMAGES = "ghcr.io/lucas19919/sepia"
MODEL_KEY = "made-up-key-of-the-update-test"
INVOICE = "Invoice/erp:500001"
UNTOUCHED = "Invoice/erp:500003"

# A model endpoint inside Sepia's own container, which only answers whoever has the key.
STAND_IN = """
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
class Model(BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def say(self, body):
        known = self.headers.get("Authorization") == "Bearer KEY"
        raw = json.dumps(body if known else {"error": {"message": "wrong key"}}).encode()
        self.send_response(200 if known else 401)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)
    def do_GET(self): self.say({"object": "list", "data": [{"id": "stand-in", "object": "model"}]})
    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        said = {"role": "assistant", "content": "ready"}
        self.say({"id": "1", "object": "chat.completion", "model": "stand-in",
                  "choices": [{"index": 0, "finish_reason": "stop", "message": said}],
                  "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}})
ThreadingHTTPServer(("127.0.0.1", 8801), Model).serve_forever()
""".replace("KEY", MODEL_KEY)


class Wrong(Exception):
    """Something the update lost or broke, or a step that didn't work."""


class Person:
    """Someone signed in to Sepia, with their browser's cookies."""

    def __init__(self, base: str):
        self.base = base
        self.web = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

    def ask(self, method: str, path: str, body=None):
        data = None if body is None else json.dumps(body).encode()
        headers = {"X-Sepia": "1", "Content-Type": "application/json"}
        request = urllib.request.Request(self.base + path, data=data, method=method, headers=headers)
        try:
            with self.web.open(request, timeout=120) as answer:
                raw = answer.read()
        except urllib.error.HTTPError as refused:
            raw = refused.read()
        try:
            return json.loads(raw)
        except ValueError:
            return raw

    def get(self, path: str):
        return self.ask("GET", path)

    def post(self, path: str, body):
        """Posts it, and stops with what Sepia said if it refused."""
        said = self.ask("POST", path, body)
        if not isinstance(said, dict) or said.get("error"):
            raise Wrong(f"{path} was refused: {str(said)[:600]}")
        return said

    def tool(self, name: str, **args):
        return self.post(f"/tools/{name}", args)

    def sign_in(self, name: str, password: str):
        self.post("/api/sign-in", {"name": name, "password": password})
        return self


def eventually(what: str, look, seconds: int = 120):
    """What `look` answers, once it answers something."""
    until = time.monotonic() + seconds
    while True:
        found = look()
        if found:
            return found
        if time.monotonic() > until:
            raise Wrong(f"{what} didn't happen within {seconds} seconds.")
        time.sleep(2)


def expect(holds, what: str):
    if not holds:
        raise Wrong(what)
    print(f"  ok  {what}")


def counts(person: Person) -> dict:
    """How many records of each of the model's own types they can read."""
    types = [t["name"] for t in person.get("/api/me")["catalog"]["types"] if not t.get("builtin")]
    return {name: person.tool("query", type=name, limit=1)["total"] for name in types}


def values(person: Person, record: str) -> dict:
    read = person.tool("read", object=record)
    return {v["name"]: v.get("value") for v in read["values"]["values"]}


def audit_lines(person: Person) -> list:
    raw = person.get("/api/audit/export")
    lines = raw if isinstance(raw, bytes) else json.dumps(raw).encode()
    return [json.loads(line) for line in lines.splitlines() if line.strip()]


def use(base: str, code: str) -> dict:
    """Uses a fresh install of the older release as people would, and says what has to be there after the update."""
    password = secrets.token_urlsafe(18)
    ada = Person(base)
    ada.post("/api/first-run", {"code": code, "name": "ada", "full_name": "Ada Berg", "password": password})
    ada.post("/api/settings", {"do": "add_role", "id": "clerk", "name": "Clerk", "spaces": ["home", "decisions", "explore"]})
    ada.post("/api/settings", {"do": "add_person", "id": "ben", "level": "restricted", "compartments": ["finance"], "password": password})
    ada.post("/api/settings", {"do": "change_account", "id": "ben", "role": "clerk"})
    ada.tool("comment", object=INVOICE, text="Rang them on Monday.")
    ada.tool("open_work", object=INVOICE, title="Ring them again")
    ada.post("/api/views", {"title": "Money owed", "query": {"type": "Invoice", "where": "this.is_overdue"}})
    ada.tool("ingest_document", id="update-memo", source="upload", filename="memo.txt", mime_type="text/plain", page_count=1,
             level="internal", links=[{"object": INVOICE, "role": "attachment"}],
             chunks=[{"chunk_index": 0, "page": 1, "char_start": 0, "char_end": 51, "text": "The zeppelin hangar pays in two parts, says finance."}])
    given = {"address": "http://127.0.0.1:8801/v1", "key": MODEL_KEY}
    ada.post("/api/setups", {"setup": "other", "do": "turn_on", "fields": given, "choices": {"model": "stand-in", "job": "copilot", "ceiling": {"level": "internal", "compartments": []}}})
    app = ada.post("/api/manager/onboardings", {"install_app": "crm"})["name"]
    ada.post(f"/api/manager/onboardings/{app}", {"do": "approve"})
    ada.post(f"/api/manager/onboardings/{app}", {"do": "publish"})
    eventually("Installing CRM", lambda: "Lead" in counts(ada))
    ada.tool("run_action", type="Lead", action="new", params={"name": "Kiosk am Markt"}, reason="They wrote to us.", key="lead")
    # One reminder may go by itself, and a larger one waits for a colleague.
    ada.tool("run_action", object=INVOICE, action="send_reminder", params={}, reason="Overdue.", key="small")
    owed = ada.tool("query", type="Invoice", where="this.is_overdue", limit=100)["records"]
    large = next(r["object"] for r in owed if r["fields"]["outstanding"]["amount"] > 20_000)
    waiting = ada.tool("run_action", object=large, action="send_reminder", params={}, reason="A large one.", key="large")
    if waiting["state"] != "waiting":
        raise Wrong(f"The larger reminder should wait for a colleague, and is {waiting['state']}.")
    print("  used it: two people, a note, work, a view, a document, a model's key, an app and two reminders")
    return {
        "password": password, "large": large, "waiting": waiting["run"], "counts": counts(ada), "values": values(ada, UNTOUCHED),
        "versions": len(ada.tool("changes").get("versions", [])), "audit": audit_lines(ada),
    }


def check(base: str, was: dict):
    """Everything `use` made is there after the update, and works."""
    ada = Person(base).sign_in("ada", was["password"])
    ben = Person(base).sign_in("ben", was["password"])
    expect(True, "both people sign in with their old passwords")
    expect(ben.get("/api/me")["role"]["name"] == "Clerk", "the colleague has their role")
    now = counts(ada)
    expect(now == was["counts"], f"every record is there: {was['counts']} before, {now} after")
    read = values(ada, UNTOUCHED)
    differs = {name: (value, read.get(name)) for name, value in was["values"].items() if read.get(name) != value}
    expect(not differs, f"an invoice's values are the same{f', except {differs}' if differs else ''}")
    kept = json.dumps(ada.tool("read", object=INVOICE), ensure_ascii=False)
    expect("Rang them on Monday." in kept, "the note is there")
    expect("Ring them again" in json.dumps(ada.tool("work", view="me")), "the work is there")
    expect("Money owed" in json.dumps(ada.tool("lists")), "the saved view is there")
    found = json.dumps(ada.tool("search_documents", query="zeppelin hangar"))
    expect("two parts" in found, "the document is found by its words")
    lead = ada.tool("query", type="Lead", limit=5)["records"][0]
    expect("Kiosk am Markt" in json.dumps(lead), "the app and the record made in it are there")
    ada.tool("run_action", object=lead["object"], action="set_stage", params={"stage": "contacted"}, reason="Rang them.", key="stage")
    eventually("Changing the app's record", lambda: "contacted" in json.dumps(values(ada, lead["object"])))
    expect(True, "a record in the app can still be changed")
    endpoints = ada.get("/api/ai/endpoints")["endpoints"]
    expect(len(endpoints) == 1, "the model is there")
    tested = ada.post("/api/settings", {"do": "test_endpoint", "id": endpoints[0]["name"]})
    expect(tested.get("ok") is True, "its sealed key still opens, and the model takes it")
    ben.tool("decide", id=was["waiting"], decision="approve")
    eventually("Sending the reminders", lambda: values(ada, INVOICE).get("reminded_at") and values(ada, was["large"]).get("reminded_at"))
    expect(True, "both reminders are sent, the one approved before the update and the one approved after it")
    expect(len(ada.tool("changes").get("versions", [])) == was["versions"], "the model's versions are there")
    log = audit_lines(ada)
    expect(log[: len(was["audit"])] == was["audit"], f"the audit log's {len(was['audit'])} entries are unchanged")
    synced = ada.post("/api/manager/sync", {})
    eventually("A sync", lambda: all(r.get("finished_at") for r in ada.get("/api/manager/pipeline")["runs"][:1]))
    expect(not synced.get("error") and counts(ada) == was["counts"], "a new sync reads the source and changes nothing")


def compose(folder: Path, file: Path, image: str, port: int, *args: str) -> str:
    env = os.environ | {"SEPIA_IMAGE": image, "SEPIA_PORT": str(port), "SEPIA_SAMPLE": "unseen"}
    command = ["docker", "compose", "-p", PROJECT, "-f", str(file), *args]
    ran = subprocess.run(command, cwd=folder, env=env, capture_output=True, text=True, encoding="utf-8")
    if ran.returncode:
        raise Wrong(f"`{' '.join(args)}` failed:\n{ran.stdout[-2000:]}{ran.stderr[-3000:]}")
    return ran.stdout


def ready(base: str):
    """Sepia answers and its worker is there."""
    try:
        return Person(base).get("/api/health").get("ready")
    except (OSError, AttributeError):
        return False


def latest_release() -> str:
    """The newest release before this checkout, which may itself be tagged for the next one."""
    listed = ["git", "tag", "--list", "v*", "--sort=-v:refname", "--no-contains", "HEAD"]
    tags = subprocess.run(listed, cwd=ROOT, capture_output=True, text=True, check=True).stdout.split()
    released = [tag for tag in tags if "-" not in tag]
    if not released:
        raise Wrong("There's no release's tag here. Run `git fetch --tags` first.")
    return released[0]


def main() -> int:
    asked = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    asked.add_argument("--from", dest="older", help="the release to start from, such as v0.1.0. The latest one, unless given")
    asked.add_argument("--to", required=True, help="the image to update to, such as sepia:local")
    asked.add_argument("--port", type=int, default=8095)
    asked.add_argument("--keep", action="store_true", help="leave it running at the end")
    given = asked.parse_args()
    older = given.older or latest_release()
    base = f"http://127.0.0.1:{given.port}"
    with tempfile.TemporaryDirectory() as made:
        folder = Path(made)
        before, after = folder / "before.yaml", ROOT / "compose.yaml"
        before.write_text(subprocess.run(["git", "show", f"{older}:compose.yaml"], cwd=ROOT, capture_output=True, text=True, encoding="utf-8", check=True).stdout, encoding="utf-8")
        was_image = f"{IMAGES}:{older.removeprefix('v')}-quickstart"
        old = lambda *args: compose(folder, before, was_image, given.port, *args)
        new = lambda *args: compose(folder, after, given.to, given.port, *args)
        stand_in = lambda run: run("exec", "-d", "sepia", "python", "-c", STAND_IN)
        running = old
        try:
            print(f"{older}, from nothing")
            old("down", "-v", "--remove-orphans")
            old("up", "-d", "--no-build")
            eventually("Starting it", lambda: ready(base), 300)
            stand_in(old)
            code = re.findall(r"\b[A-Z0-9]{4}(?:-[A-Z0-9]{4}){3}\b", old("logs", "sepia"))[-1]
            was = use(base, code)
            print(f"updating it to {given.to}")
            running = new
            new("up", "-d", "--no-build", "--pull", "never")
            eventually("Starting the new one", lambda: ready(base), 300)
            stand_in(new)
            check(base, was)
            print("The update kept everything.")
            return 0
        except Wrong as wrong:
            print(f"  WRONG  {wrong}", file=sys.stderr)
            try:
                print("What Sepia said last:\n" + running("logs", "--tail", "40", "sepia"), file=sys.stderr)
            except Wrong:
                pass
            return 1
        finally:
            if not given.keep:
                running("down", "-v", "--remove-orphans")


if __name__ == "__main__":
    sys.exit(main())
