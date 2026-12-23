"""A stand-in for the agent's model in the order-to-cash showcase (SHOWCASE.md). It isn't a model and decides nothing:
it answers every piece of work Sepia gives the agent the same way, by proposing `send_reminder` on the invoice the work
is about, and then saying what came of it. So the showcase measures Sepia's loop (signals, the agent's limits, approvals,
the outbox, the holdout and value) and not a model's judgement. Any OpenAI-compatible endpoint can take its place in
Settings.

    python samples/unseen/showcase/model.py     # prints {"port": port}, and answers on 127.0.0.1 until stdin closes

It's shaped like an OpenAI-compatible chat endpoint: `POST /v1/chat/completions`. It reports the tokens a model would
have been sent, about four characters to a token, so the agent's spend and its cap work as they would with a hosted
model. It keeps nothing it's sent.
"""

import json
import re
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

# The record a piece of work is about, as Sepia writes it into the agent's question.
OBJECT = re.compile(r'"object":\s*"([^"]+)"')


def tokens(text: str) -> int:
    return max(1, len(text) // 4)


def turn(messages: list) -> dict:
    """The agent's next turn: propose the reminder if it hasn't yet, and otherwise say what came of it."""
    question = next((m.get("content") or "" for m in messages if m.get("role") == "user"), "")
    found = OBJECT.search(question)
    asked = any(m.get("role") == "assistant" and m.get("tool_calls") for m in messages)
    if found and not asked:
        target = found.group(1)
        args = {
            "object": target,
            "action": "send_reminder",
            # Sepia refuses a number a model writes without citing where it read it, so the reason has none.
            "reason": "It's overdue, and no reminder has gone to the customer this week.",
            "key": f"showcase-reminder-{target}",
        }
        return {"role": "assistant", "content": None, "tool_calls": [{"id": "call_0", "type": "function", "function": {"name": "run_action", "arguments": json.dumps(args)}}]}
    answer = next((m.get("content") or "" for m in reversed(messages) if m.get("role") == "tool"), "")
    if not found:
        text = "There's no invoice in this piece of work, so I left it."
    elif '"error"' in answer:
        text = "Sepia refused the reminder, so I left it for a person."
    elif '"waiting"' in answer:
        text = "I proposed a reminder, and it waits for a person's approval."
    else:
        text = "I sent the customer a reminder."
    return {"role": "assistant", "content": text}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, status: int, body: dict):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        try:
            body = json.loads(self.rfile.read(length) or b"{}")
        except ValueError:
            return self.reply(400, {"error": {"message": "The request isn't JSON."}})
        if not self.path.rstrip("/").endswith("/chat/completions"):
            return self.reply(404, {"error": {"message": "This stand-in only answers chat completions."}})
        messages = body.get("messages") or []
        message = turn(messages)
        sent = json.dumps(messages) + json.dumps(body.get("tools") or [])
        written = json.dumps(message)
        usage = {"prompt_tokens": tokens(sent), "completion_tokens": tokens(written)}
        usage["total_tokens"] = usage["prompt_tokens"] + usage["completion_tokens"]
        finish = "tool_calls" if message.get("tool_calls") else "stop"
        self.reply(200, {"id": "chatcmpl-stand-in", "object": "chat.completion", "model": "stand-in", "choices": [{"index": 0, "message": message, "finish_reason": finish}], "usage": usage})


def main() -> int:
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    print(json.dumps({"port": server.server_address[1]}), flush=True)
    # It runs until whoever started it closes its stdin, so it never outlives them.
    sys.stdin.read()
    server.shutdown()
    return 0


if __name__ == "__main__":
    sys.exit(main())
