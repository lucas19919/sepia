"""A local server shaped like an OpenAI-compatible model endpoint, for tests.

For chat, it gives the replies a test scripted, in order, and for embeddings, vectors worked out from the words, so the
same words give the same vector and shared words give close ones. For reranking, a passage scores by how many of the
question's words it has, or a test names words that put a passage first. It keeps every request, so a test can check exactly
what would have left the firm. It can't prove how a real model behaves. Only a real model can.

    py -3 tests/fakes/model.py     # prints {"port": port}, and runs until stdin closes
    py -3 tests/fakes/model.py --port PORT   # the same, on that port, as the browser tests run it

With `--relay`, nothing is scripted: each chat request waits for someone else to answer it, which is how a real model
is tried without an API key. It's driven from outside with `next` and `reply`:

    py -3 tests/fakes/model.py --relay --port PORT   # in the background
    py -3 tests/fakes/model.py next PORT          # waits for a request, and prints what the model needs to read
    py -3 tests/fakes/model.py reply PORT < FILE  # answers it, with `text`, and `calls` each with a `name` and `args`
"""

import hashlib
import json
import math
import queue
import re
import sys
import threading
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

KEY_NEEDED = "fake-model-key"
LENGTH = 16


class State:
    def __init__(self, relay: bool):
        self.lock = threading.Lock()
        self.relay = relay
        self.script = []
        self.requests = []
        self.embedded = []
        self.reranked = []
        self.first = None
        self.require_key = False
        self.fail_with = None
        self.delay_ms = 0
        self.fail_after = None
        # The request waiting for whoever stands in for the model. Asking for it doesn't take it, only answering does,
        # so a `next` that's given up can't swallow it.
        self.pending = None
        self.changed = threading.Condition(self.lock)
        self.replies = queue.Queue()


def vector_of(text: str) -> list:
    """Each word lands on a few places in the vector, so texts sharing words point the same way."""
    vector = [0.0] * LENGTH
    for word in re.findall(r"\w+", text.lower()):
        digest = hashlib.sha256(word.encode()).digest()
        for i in range(3):
            vector[digest[i] % LENGTH] += 1.0 if digest[i + 3] % 2 else -1.0
    size = math.sqrt(sum(x * x for x in vector)) or 1.0
    if not any(vector):
        vector[0] = 1.0
    return [x / size for x in vector]


def message_from(step: dict) -> dict:
    """A model's turn, written shortly as `text`, and `calls` each with a `name` and `args`."""
    message = {"role": "assistant", "content": step.get("text")}
    calls = [{"id": f"call_{i}", "type": "function", "function": {"name": c["name"], "arguments": c.get("raw") or json.dumps(c["args"])}} for i, c in enumerate(step.get("calls", []))]
    if calls:
        message["tool_calls"] = calls
    return message


def unanswered_calls(messages: list) -> list:
    missing = []
    for i, message in enumerate(messages):
        for call in message.get("tool_calls") or []:
            answered = False
            for later in messages[i + 1:]:
                if later["role"] != "tool":
                    break
                answered = answered or later.get("tool_call_id") == call["id"]
            if not answered:
                missing.append(call["id"])
    return missing


def earlier_result(messages: list, reference: str, pointer: str):
    """A value from the result of an earlier tool call in this conversation, by its reference and a JSON pointer."""
    for message in messages:
        if message.get("role") != "tool":
            continue
        try:
            content = json.loads(message.get("content") or "")
        except ValueError:
            continue
        if isinstance(content, dict) and content.get("call") == reference:
            value = content.get("result")
            for part in pointer.split("/")[1:]:
                part = part.replace("~1", "/").replace("~0", "~")
                value = value[int(part)] if isinstance(value, list) else (value or {}).get(part)
            return value
    return None


def filled_in(step, messages: list):
    """A scripted step with each string written `{{c3/changed/0/object}}` replaced by that value from an earlier
    result, so a script can use what only Sepia knows, such as the id of a record an action just made."""
    if isinstance(step, dict):
        return {key: filled_in(value, messages) for key, value in step.items()}
    if isinstance(step, list):
        return [filled_in(value, messages) for value in step]
    if isinstance(step, str):
        found = re.fullmatch(r"\{\{(c\d+)(/[^}]*)\}\}", step)
        if found:
            return earlier_result(messages, found.group(1), found.group(2))
    return step


def completion(message: dict) -> dict:
    return {"id": "chatcmpl-fake", "object": "chat.completion", "model": "fake", "choices": [{"index": 0, "message": message, "finish_reason": "stop"}], "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}}


class Handler(BaseHTTPRequestHandler):
    state: State = None

    def log_message(self, *args):
        pass

    def reply(self, status: int, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def body(self):
        return json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or b"{}")

    def do_GET(self):
        if self.path == "/_requests":
            with self.state.lock:
                return self.reply(200, {"chat": self.state.requests, "embedded": self.state.embedded, "reranked": self.state.reranked})
        if self.path == "/_next":
            with self.state.changed:
                self.state.changed.wait_for(lambda: self.state.pending is not None, timeout=20)
                pending = self.state.pending
            return self.reply(200, pending if pending is not None else {"nothing": True})
        return self.reply(404, {"error": {"message": "no such route"}})

    def do_POST(self):
        if self.path == "/_script":
            with self.state.lock:
                self.state.script = self.body()
            return self.reply(200, {"ok": True})
        if self.path == "/_settings":
            settings = self.body()
            with self.state.lock:
                self.state.require_key = settings.get("require_key", False)
                self.state.fail_with = settings.get("fail_with")
                self.state.delay_ms = settings.get("delay_ms", 0)
                self.state.fail_after = settings.get("fail_after")
                self.state.first = settings.get("first")
            return self.reply(200, {"ok": True})
        if self.path == "/_reply":
            answer = self.body()
            with self.state.lock:
                self.state.pending = None
            self.state.replies.put(answer)
            return self.reply(200, {"ok": True})
        body = self.body()
        with self.state.lock:
            need_key = self.state.require_key
            fail_with = self.state.fail_with
        if need_key and self.headers.get("Authorization") != f"Bearer {KEY_NEEDED}":
            return self.reply(401, {"error": {"message": "That key isn't right."}})
        if fail_with:
            return self.reply(fail_with, {"error": {"message": "It's not working right now."}})
        with self.state.lock:
            if self.state.fail_after is not None:
                if self.state.fail_after == 0:
                    return self.reply(400, {"error": {"message": "It's stopped working."}})
                self.state.fail_after -= 1
        if self.path == "/v1/embeddings":
            with self.state.lock:
                self.state.embedded.extend(body["input"])
            return self.reply(200, {"object": "list", "model": body["model"], "data": [{"index": i, "embedding": vector_of(t)} for i, t in enumerate(body["input"])], "usage": {"prompt_tokens": 1, "total_tokens": 1}})
        if self.path == "/v1/rerank":
            words = lambda text: set(re.findall(r"\w+", text.lower()))
            with self.state.lock:
                self.state.reranked.append(body)
                first = self.state.first
            asked = words(body["query"])
            scores = [1.0 if first and first in d else len(asked & words(d)) / (len(asked) + 1) for d in body["documents"]]
            found = sorted(({"index": i, "relevance_score": s} for i, s in enumerate(scores)), key=lambda r: -r["relevance_score"])
            return self.reply(200, {"model": body["model"], "results": found, "usage": {"total_tokens": 7}})
        if self.path == "/v1/chat/completions":
            # A real endpoint refuses a conversation with a tool call nobody answered.
            unanswered = unanswered_calls(body["messages"])
            if unanswered:
                return self.reply(400, {"error": {"message": f"An assistant message with tool_calls must be followed by tool messages: {unanswered}"}})
            with self.state.lock:
                self.state.requests.append(body)
                delay = self.state.delay_ms
            if self.state.relay:
                with self.state.changed:
                    self.state.pending = body
                    self.state.changed.notify_all()
                return self.reply(200, completion(message_from(self.state.replies.get())))
            time.sleep(delay / 1000)
            with self.state.lock:
                if not self.state.script:
                    return self.reply(200, completion({"role": "assistant", "content": "I've run out of things to say."}))
                step = self.state.script.pop(0)
            return self.reply(200, completion(message_from(filled_in(step, body["messages"]))))
        return self.reply(404, {"error": {"message": "no such route"}})


def serve(relay: bool, port: int = 0) -> int:
    state = State(relay)
    server = ThreadingHTTPServer(("127.0.0.1", port), type("ModelHandler", (Handler,), {"state": state}))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server.server_port


def drive(command: str, port: str):
    """What someone standing in for the model runs."""
    if command == "next":
        started = time.monotonic()
        while True:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/_next", timeout=60) as response:
                request = json.loads(response.read())
            if not request.get("nothing"):
                break
            if time.monotonic() - started > 600:
                print("There's nothing waiting.")
                return
        # What's new since the model last spoke, and the tools the first time, the way a model keeps track of a chat.
        messages = request["messages"]
        spoke = max((i for i, m in enumerate(messages) if m["role"] == "assistant"), default=-1)
        shown = {"new_messages": messages[spoke + 1:]}
        if spoke < 0:
            shown["tools"] = [t["function"] for t in request.get("tools", [])]
        print(json.dumps(shown, indent=1, ensure_ascii=False))
    else:
        request = urllib.request.Request(f"http://127.0.0.1:{port}/_reply", data=sys.stdin.buffer.read(), headers={"Content-Type": "application/json"})
        urllib.request.urlopen(request, timeout=30).read()
        print("Sent.")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] in ("next", "reply"):
        drive(sys.argv[1], sys.argv[2])
    elif "--relay" in sys.argv:
        # Someone drives this by hand, in the background, so it stays until it's stopped.
        print(json.dumps({"port": serve(True, int(sys.argv[sys.argv.index("--port") + 1]))}), flush=True)
        while True:
            time.sleep(3600)
    else:
        port = int(sys.argv[sys.argv.index("--port") + 1]) if "--port" in sys.argv else 0
        print(json.dumps({"port": serve(False, port)}), flush=True)
        sys.stdin.read()
