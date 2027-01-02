"""A local server shaped like Snowflake's SQL API. It doesn't run SQL: it answers each query a test gave it an answer for,
by what the query starts with, with rows in the text form Snowflake gives them, two to a part, the later parts compressed.
The token is `snow-fake-token`. A test sets `STATE` in its own process.
"""

from __future__ import annotations

import gzip
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

TOKEN = "snow-fake-token"


class State:
    def __init__(self):
        self.reset()

    def reset(self):
        # Each `(start of a query, columns as (name, type, scale), rows)`, the first that fits answering.
        self.answers: list[tuple[str, list[tuple], list[list]]] = []
        self.asked: list[dict] = []
        self.results: list[dict] = []
        # How many times a query is still running when it's asked about.
        self.running = 0


STATE = State()


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

    def reply(self, status: int, body, packed: bool = False):
        data = json.dumps(body).encode()
        data = gzip.compress(data) if packed else data
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        if packed:
            self.send_header("Content-Encoding", "gzip")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def refused(self) -> bool:
        if self.headers.get("Authorization") == f"Bearer {TOKEN}" and self.headers.get("X-Snowflake-Authorization-Token-Type") == "PROGRAMMATIC_ACCESS_TOKEN" and self.headers.get("User-Agent"):
            return False
        self.reply(401, {"code": "390303", "message": f"Programmatic access token is invalid: {self.headers.get('Authorization')}"})
        return True

    def given(self, handle: int):
        result = STATE.results[handle]
        if STATE.running:
            STATE.running -= 1
            return self.reply(202, {"code": "333334", "message": "Asynchronous execution in progress.", "statementHandle": f"h-{handle}", "statementStatusUrl": "https://evil.example/status"})
        parts = result["parts"]
        return self.reply(200, {
            "code": "090001", "statementHandle": f"h-{handle}", "data": parts[0],
            "resultSetMetaData": {"numRows": sum(map(len, parts)), "format": "jsonv2", "partitionInfo": [{"rowCount": len(p)} for p in parts],
                                  "rowType": [{"name": name, "type": kind, "scale": scale, "nullable": True} for name, kind, scale in result["columns"]]},
        })

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)))
        if self.refused():
            return None
        STATE.asked.append(body)
        said = " ".join(body["statement"].split())
        for start, columns, rows in STATE.answers:
            if said.startswith(start):
                STATE.results.append({"columns": columns, "parts": [rows[n:n + 2] for n in range(0, len(rows), 2)] or [[]]})
                return self.given(len(STATE.results) - 1)
        return self.reply(422, {"code": "002003", "sqlState": "02000", "message": f"SQL compilation error: Object does not exist or not authorized, for {TOKEN}."})

    def do_GET(self):
        if self.refused():
            return None
        parts = urlsplit(self.path)
        handle = int(parts.path.rsplit("h-", 1)[1])
        part = parse_qs(parts.query).get("partition")
        return self.reply(200, {"data": STATE.results[handle]["parts"][int(part[0])]}, packed=True) if part else self.given(handle)


def serve(port: int = 0) -> dict:
    """Starts the server on a thread, and gives its port."""
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return {"snowflake": server.server_address[1]}
