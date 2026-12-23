"""A stand-in for the agents' model in the master data showcase (SHOWCASE.md). It isn't a model and judges nothing: it
answers each piece of work Sepia gives an agent the same way every time, by what the work is about, and then says what
came of it. So the showcase measures Sepia's loop (signals, approvals, the outbox, the next sync, the holdout and value)
and not a model's judgement. Any OpenAI-compatible endpoint can take its place in Settings.

    python samples/crm/showcase/model.py     # prints {"port": port}, and answers on 127.0.0.1 until stdin closes

What it does with each piece of work:
- Two systems writing to different addresses at a firm (`GoldenCustomer.emails_disagree`): it reads the golden record,
  and proposes the address the actions' `use_when` says wins: sales', unless mail to it bounced, and then billing's.
- A firm that's one record in both systems with no golden record (`Customer.not_joined`): it proposes giving billing
  sales' account number.

It's shaped like an OpenAI-compatible chat endpoint: `POST /v1/chat/completions`. It reports the tokens a model would
have been sent, about four characters to a token, so the agents' spend and its cap work as they would with a hosted
model. It keeps nothing it's sent.
"""

import json
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def tokens(text: str) -> int:
    return max(1, len(text) // 4)


def calls(*made: tuple) -> dict:
    return {"role": "assistant", "content": None, "tool_calls": [
        {"id": f"call_{n}", "type": "function", "function": {"name": name, "arguments": json.dumps(args)}} for n, (name, args) in enumerate(made)
    ]}


def say(text: str) -> dict:
    return {"role": "assistant", "content": text}


def about(messages: list) -> dict:
    """What the piece of work is about: the JSON Sepia puts after the first line of the agent's question."""
    question = next((m.get("content") or "" for m in messages if m.get("role") == "user"), "")
    _, _, rest = question.partition("\n")
    try:
        return json.loads(rest)
    except ValueError:
        return {}


def results(messages: list) -> list:
    """What each tool call so far gave, in order, as JSON: Sepia sends each as its call's reference and its result."""
    out = []
    for m in messages:
        if m.get("role") == "tool":
            try:
                given = json.loads(m.get("content") or "{}")
            except ValueError:
                given = {}
            out.append(given.get("result", given) if isinstance(given, dict) else {})
    return out


def value_of(read: dict, name: str):
    """One value from a `read` of a record's values, or None."""
    for item in (read.get("values") or {}).get("values") or []:
        if item.get("name") == name:
            return item.get("value")
    return None


def outcome(result: dict, what: str) -> str:
    if result.get("error"):
        return f"Sepia refused to {what}, so I left it for a person."
    if result.get("state") == "waiting":
        return f"I proposed to {what}, and it waits for a person's approval."
    return f"I did it: {what}."


def turn(messages: list) -> dict:
    work = about(messages)
    target = work.get("object") or ""
    rule = work.get("rule") or (work.get("flag") or {}).get("rule")
    done = results(messages)
    # How many turns of tool calls it has made on this piece of work.
    step = sum(1 for m in messages if m.get("role") == "assistant" and m.get("tool_calls"))
    key = f"showcase-{rule}-{target}"

    if rule == "emails_disagree" and target.startswith("GoldenCustomer/"):
        if step == 0:
            return calls(("read", {"object": target, "parts": ["values"]}))
        if step == 1:
            bounced = value_of(done[0], "sales_email_bounced") is True
            action, reason = (
                ("use_billing_email", "Mail to sales' address bounced, so billing's address is the one that reaches the firm.")
                if bounced
                else ("use_sales_email", "Sales owns who we write to at the firm, and mail to its address hasn't bounced.")
            )
            return calls(("run_action", {"object": target, "action": action, "reason": reason, "key": key}))
        return say(outcome(done[-1], "make both systems write to the same address"))

    if rule == "not_joined" and target.startswith("Customer/"):
        if step == 0:
            reason = "The firm is one record in both systems, and billing doesn't hold sales' account number."
            return calls(("run_action", {"object": target, "action": "copy_account_number_to_billing", "reason": reason, "key": key}))
        return say(outcome(done[-1], "give billing sales' account number"))

    return say("This isn't work I know how to do, so I left it.")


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
        usage = {"prompt_tokens": tokens(sent), "completion_tokens": tokens(json.dumps(message))}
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
