"""A local server shaped like Discord's API, for tests.

    py -3 tests/fakes/discord.py     # prints {"port": port}, and runs until stdin closes
    py -3 tests/fakes/discord.py --port PORT   # the same, on that port

Discord's API, as Sepia calls it, under /api, each needing the bot token `Bot fake-discord-token`:
- `POST /api/users/@me/channels` with `{"recipient_id"}` opens (or finds) a person's direct channel with the bot, and
  answers `{"id": "dm-USER", "type": 1}`. It isn't kept as a post.
- `POST /api/channels/CHANNEL/messages` keeps the message and answers it with a new `id` and its `channel_id`. A
  `nonce` sent again with `enforce_nonce` answers the message it made the first time, and isn't kept again.
- `PATCH /api/channels/CHANNEL/messages/ID` keeps the edit, and answers the message.
- `GET /api/channels/CHANNEL/messages?after=ID&limit=N` answers the messages in the channel after that id, newest
  first: the bot's own, and any a test wrote as a person with `/_reply`.

What a test drives it with:
- `GET /_posts` lists every create and edit it kept, in order, as `{"method": "create" | "edit", "channel", "id",
  "body"}`.
- `POST /_fail` with a list says how the next posts or edits go wrong, one entry each: `{"status": 429,
  "retry_after": 0}` answers that status without keeping the post, `{"status": 403, "code": 50007}` refuses it, and
  `{"drop": true}` keeps the post, as Discord would have posted it, then closes the connection without answering.
- `POST /_reply` with `{"channel", "author", "content", "reference"}` writes a message as a person into a channel,
  replying to the message `reference` if given, and answers `{"id"}`.

Interactions are signed and sent by the tests themselves, with Ed25519, so this needs nothing beyond Python. It stands
in for Discord's shape, and can't prove how Discord itself behaves.
"""

import json
import sys
import threading
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TOKEN = "Bot fake-discord-token"
BOT = "900000000000000001"


class State:
    def __init__(self):
        self.lock = threading.Lock()
        self.posts = []
        self.failures = []
        self.messages = {}  # channel -> list of messages
        self.nonces = {}
        self.next_id = 1100000000000000000

    def new_id(self) -> str:
        self.next_id += 1
        return str(self.next_id)


STATE = State()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, *args):
        pass

    def reply(self, status: int, value, headers=None):
        data = json.dumps(value).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        for name, val in (headers or {}).items():
            self.send_header(name, val)
        self.end_headers()
        self.wfile.write(data)

    def read_body(self) -> str:
        length = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(length).decode() if length else ""

    def authorized(self) -> bool:
        if self.headers.get("Authorization") != TOKEN:
            self.reply(401, {"message": "401: Unauthorized", "code": 0})
            return False
        return True

    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        if url.path == "/_posts":
            with STATE.lock:
                return self.reply(200, list(STATE.posts))
        parts = url.path.strip("/").split("/")
        if parts[:2] == ["api", "channels"] and len(parts) == 4 and parts[3] == "messages":
            if not self.authorized():
                return
            query = urllib.parse.parse_qs(url.query)
            after = query.get("after", ["0"])[0]
            limit = int(query.get("limit", ["50"])[0])
            with STATE.lock:
                found = [m for m in STATE.messages.get(parts[2], []) if (len(m["id"]), m["id"]) > (len(after), after)]
            found.sort(key=lambda m: (len(m["id"]), m["id"]), reverse=True)
            return self.reply(200, found[:limit])
        self.reply(404, {"message": "404: Not Found", "code": 0})

    def failure(self):
        with STATE.lock:
            return STATE.failures.pop(0) if STATE.failures else None

    def failed(self, failure) -> bool:
        if failure and "status" in failure:
            status = failure["status"]
            if status == 429:
                self.reply(429, {"message": "You are being rate limited.", "retry_after": failure.get("retry_after", 1), "global": False}, {"Retry-After": str(failure.get("retry_after", 1))})
            else:
                self.reply(status, {"message": failure.get("message", "Cannot send messages to this user"), "code": failure.get("code", 50007)})
            return True
        return False

    def do_POST(self):
        text = self.read_body()
        if self.path == "/_fail":
            with STATE.lock:
                STATE.failures.extend(json.loads(text or "[]"))
            return self.reply(200, {"ok": True})
        if self.path == "/_reply":
            order = json.loads(text)
            with STATE.lock:
                message = {"id": STATE.new_id(), "channel_id": order["channel"], "author": {"id": order["author"]}, "content": order["content"], "type": 0}
                if order.get("reference"):
                    message["type"] = 19
                    message["message_reference"] = {"message_id": order["reference"], "channel_id": order["channel"]}
                STATE.messages.setdefault(order["channel"], []).append(message)
            return self.reply(200, {"id": message["id"]})
        if not self.authorized():
            return
        try:
            body = json.loads(text or "{}")
        except ValueError:
            return self.reply(400, {"message": "400: Bad Request", "code": 50109})
        parts = self.path.strip("/").split("/")
        if parts == ["api", "users", "@me", "channels"]:
            return self.reply(200, {"id": f"dm-{body.get('recipient_id')}", "type": 1})
        if parts[:2] == ["api", "channels"] and len(parts) == 4 and parts[3] == "messages":
            channel = parts[2]
            failure = self.failure()
            if self.failed(failure):
                return
            with STATE.lock:
                nonce = body.get("nonce")
                if nonce and body.get("enforce_nonce") and nonce in STATE.nonces:
                    message = STATE.nonces[nonce]
                else:
                    message = {"id": STATE.new_id(), "channel_id": channel, "author": {"id": BOT, "bot": True}, "content": body.get("content", ""), "type": 0}
                    STATE.messages.setdefault(channel, []).append(message)
                    STATE.posts.append({"method": "create", "channel": channel, "id": message["id"], "body": body})
                    if nonce:
                        STATE.nonces[nonce] = message
            if failure and failure.get("drop"):
                # Posted, as far as Discord is concerned, but the answer never arrives.
                self.close_connection = True
                return
            return self.reply(200, message)
        self.reply(404, {"message": "404: Not Found", "code": 0})

    def do_PATCH(self):
        text = self.read_body()
        if not self.authorized():
            return
        parts = self.path.strip("/").split("/")
        if parts[:2] == ["api", "channels"] and len(parts) == 5 and parts[3] == "messages":
            channel, message_id = parts[2], parts[4]
            failure = self.failure()
            if self.failed(failure):
                return
            body = json.loads(text or "{}")
            with STATE.lock:
                known = next((m for m in STATE.messages.get(channel, []) if m["id"] == message_id), None)
                if known is None:
                    return self.reply(404, {"message": "Unknown Message", "code": 10008})
                STATE.posts.append({"method": "edit", "channel": channel, "id": message_id, "body": body})
            return self.reply(200, known)
        self.reply(404, {"message": "404: Not Found", "code": 0})


def main():
    port = int(sys.argv[sys.argv.index("--port") + 1]) if "--port" in sys.argv else 0
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    print(json.dumps({"port": server.server_address[1]}), flush=True)
    sys.stdin.read()
    server.shutdown()


if __name__ == "__main__":
    main()
