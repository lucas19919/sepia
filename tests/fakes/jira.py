"""A local server shaped like the parts of Jira Cloud's REST API v3 that Sepia uses. The login is `mara@example.com` with
the token `jira-fake-token`. A login it doesn't know gets what a stranger would: no issues, and no error. Every write moves
its clock on an hour, from 2026-01-01. A test posts `/_put` (issues), `/_touch`, `/_field`, `/_deny` (paths), `/_loop` or
`/_reset`.

    py -3 tests/fakes/jira.py     # prints {"jira": port}, and runs until stdin closes
"""

from __future__ import annotations

import argparse
import base64
import itertools
import json
import re
import sys
import threading
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

LOGIN = ("mara@example.com", "jira-fake-token")
START = datetime(2026, 1, 1, tzinfo=timezone.utc)
USERS = [
    {"accountId": "5b10a", "accountType": "atlassian", "displayName": "Mara Lind", "emailAddress": "mara@example.com", "active": True},
    {"accountId": "5b10b", "accountType": "app", "displayName": "Automation", "active": True},
]
PROJECTS = [
    {"id": "10000", "key": "OPS", "name": "Operations", "projectTypeKey": "service_desk", "lead": USERS[0], "projectCategory": {"id": "1", "name": "Internal"}},
    {"id": "10001", "key": "WEB", "name": "Website", "projectTypeKey": "software", "lead": USERS[0]},
]


class State:
    def __init__(self):
        self.lock = threading.RLock()
        self.reset()

    def reset(self):
        self.issues: dict[str, dict] = {}
        self.ids, self.hours = itertools.count(20001), itertools.count(1)
        self.fields = [{"id": "summary", "name": "Summary", "custom": False, "schema": {"type": "string", "system": "summary"}}]
        self.denied: set[str] = set()
        self.loop = False
        self.searches: list[dict] = []

    def stamp(self) -> str:
        """A time as Jira writes one, in the zone of whoever asks."""
        return (START + timedelta(hours=next(self.hours))).astimezone(timezone(timedelta(hours=2))).strftime("%Y-%m-%dT%H:%M:%S.000%z")


STATE = State()


def _when(text: str) -> datetime:
    return datetime.strptime(text, "%Y-%m-%dT%H:%M:%S.%f%z")


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

    def reply(self, status: int, body, **headers):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        for name, value in headers.items():
            self.send_header(name.replace("_", "-"), value)
        self.end_headers()
        self.wfile.write(data)

    def known(self) -> bool:
        return self.headers.get("Authorization") == "Basic " + base64.b64encode(":".join(LOGIN).encode()).decode()

    def refused(self, path: str) -> bool:
        if path in STATE.denied:
            self.reply(403, {"errorMessages": [f"You do not have permission, {LOGIN[0]}."]})
            return True
        return False

    def do_GET(self):
        parts = urlsplit(self.path)
        query = {k: v[0] for k, v in parse_qs(parts.query).items()}
        with STATE.lock:
            if parts.path == "/_seen":
                return self.reply(200, {"searches": STATE.searches})
            path = parts.path.removeprefix("/rest/api/3/")
            if self.refused(path):
                return None
            if path == "myself":
                return self.reply(200, USERS[0]) if self.known() else self.reply(401, {"message": f"Client must be authenticated, not {self.headers.get('Authorization')}"})
            start, size = int(query.get("startAt", 0)), int(query.get("maxResults", 50))
            if path == "field":
                return self.reply(200, STATE.fields)
            if path == "users/search":
                return self.reply(200, USERS[start:start + size])
            if path == "project/search":
                return self.reply(200, {"startAt": start, "maxResults": size, "total": len(PROJECTS), "isLast": start + size >= len(PROJECTS), "values": PROJECTS[start:start + size]})
        return self.reply(404, {"errorMessages": ["Not found"]})

    def do_POST(self):
        given = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)) or b"{}")
        with STATE.lock:
            if self.path.startswith("/_"):
                return self.control(self.path, given)
            if self.path != "/rest/api/3/search/jql":
                return self.reply(410, {"errorMessages": ["The requested API has been removed."]})
            if self.refused("search/jql"):
                return None
            return self.search(given)

    def search(self, given: dict):
        STATE.searches.append(given)
        if not self.known():
            return self.reply(200, {"issues": [], "isLast": True})
        asked = re.fullmatch(r'(?:created >= "1970-01-01"|updated >= -(\d+)m) ORDER BY created ASC, key ASC', given["jql"])
        if not asked:
            return self.reply(400, {"errorMessages": [f"Unbounded or unknown: {given['jql']}"]})
        issues = sorted(STATE.issues.values(), key=lambda i: int(i["id"]))
        if asked[1]:
            since = datetime.now(timezone.utc) - timedelta(minutes=int(asked[1]))
            issues = [i for i in issues if _when(i["fields"]["updated"]) >= since]
        start, size = int(given.get("nextPageToken") or 0), min(given.get("maxResults", 50), 2)
        some = [{"id": i["id"], "key": i["key"], "fields": {f: i["fields"].get(f) for f in given["fields"]}} for i in issues[start:start + size]]
        answer = {"issues": some, "isLast": start + size >= len(issues)}
        if not answer["isLast"]:
            answer["nextPageToken"] = "2" if STATE.loop else str(start + size)
        return self.reply(200, answer)

    def control(self, path: str, given: dict):
        if path == "/_reset":
            STATE.reset()
        elif path == "/_put":
            made = []
            for fields in given["issues"]:
                number, now = str(next(STATE.ids)), STATE.stamp()
                STATE.issues[number] = {"id": number, "key": f"OPS-{number}", "fields": {"project": {"id": "10000", "key": "OPS"}, "created": now, "updated": now, **fields}}
                made.append(number)
            return self.reply(200, made)
        elif path == "/_touch":
            STATE.issues[str(given["id"])]["fields"].update({**given["fields"], "updated": STATE.stamp()})
        elif path == "/_field":
            STATE.fields.append({"custom": True, **given})
        elif path == "/_deny":
            STATE.denied = set(given["paths"])
        elif path == "/_loop":
            STATE.loop = True
        else:
            return self.reply(404, {})
        return self.reply(200, {})


def serve(port: int = 0) -> dict:
    """Starts the server on a thread, and gives its port."""
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return {"jira": server.server_address[1]}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="A local server shaped like Jira Cloud's REST API.")
    parser.add_argument("--port", type=int, default=0, help="the port, or any free one")
    args = parser.parse_args()
    print(json.dumps(serve(args.port)), flush=True)
    sys.stdin.read()
