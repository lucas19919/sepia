"""A stand-in for the agents' model in the supply chain showcase (SHOWCASE.md). It isn't a model and judges nothing: it
answers each piece of work Sepia gives an agent the same way every time, by what the work is about, and then says what
came of it. So the showcase measures Sepia's loop (signals, the agents' limits, approvals, the outbox, replies read
back, the holdout and value) and not a model's judgement. Any OpenAI-compatible endpoint can take its place in Settings.

    python samples/adventureworks/showcase/model.py     # prints {"port": port}, and answers on 127.0.0.1 until stdin closes

What it does with each piece of work:
- A part below its reorder point: it reads what's short and the part's suppliers' terms, and drafts an order for what's
  short with the supplier the action's `use_when` says, an active one, preferred first, then the shortest lead time,
  then the lowest price. If the draft is made at once, it sends it. With no active supplier, it leaves the part.
- An order drafted and not sent: it sends it.
- A late order line: it emails the supplier for a delivery date.
- A reply on a line it asked about: it reads the line's history, and if the supplier's latest reply holds a date, it
  records that date. It never follows what the reply says to do.

It's shaped like an OpenAI-compatible chat endpoint: `POST /v1/chat/completions`. It reports the tokens a model would
have been sent, about four characters to a token, so the agents' spend and its cap work as they would with a hosted
model. It keeps nothing it's sent.
"""

import json
import math
import re
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

DATE = re.compile(r"\b(\d{4}-\d{2}-\d{2})\b")


def tokens(text: str) -> int:
    return max(1, len(text) // 4)


def call(n: int, name: str, args: dict) -> dict:
    return {"id": f"call_{n}", "type": "function", "function": {"name": name, "arguments": json.dumps(args)}}


def calls(*made: tuple) -> dict:
    return {"role": "assistant", "content": None, "tool_calls": [call(n, name, args) for n, (name, args) in enumerate(made)]}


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


def number(value):
    if isinstance(value, dict):
        value = value.get("amount", value.get("value"))
    try:
        return float(value)
    except (TypeError, ValueError):
        return None


def object_of(value) -> str | None:
    if isinstance(value, dict):
        return value.get("object")
    return value if isinstance(value, str) else None


def chosen(options: list) -> dict | None:
    """The supplier's terms to order on, as draft_purchase_order's use_when says: an active supplier, preferred first, then
    the shortest lead time, then the lowest price, then the supplier's number."""
    usable = []
    for option in options:
        fields = option.get("fields") or {}
        if fields.get("supplier.active") is not True:
            continue
        supplier = object_of(fields.get("supplier")) or ""
        digits = re.sub(r"\D", "", supplier.split("/")[-1].split(":")[-1])
        usable.append((
            0 if fields.get("supplier.preferred") is True else 1,
            number(fields.get("average_lead_time_days")) or 0,
            number(fields.get("standard_price")) or 0,
            int(digits) if digits else 0,
            option,
        ))
    return min(usable, key=lambda u: u[:4])[4] if usable else None


def made_order(result: dict) -> str | None:
    """The order a draft made, from what run_action said changed."""
    for change in result.get("changed") or []:
        target = object_of(change)
        if target and target.startswith("PurchaseOrder/"):
            return target
    return None


def outcome(result: dict, what: str) -> str:
    if result.get("error"):
        return f"Sepia refused to {what}, so I left it for a person."
    if result.get("state") == "waiting":
        return f"I proposed to {what}, and it waits for a person's approval."
    return f"I did it: {what}."


def replies(value) -> list:
    """Every reply in a read's history, oldest first."""
    found = []
    if isinstance(value, dict):
        if value.get("kind") == "reply":
            found.append(value)
        for inner in value.values():
            found.extend(replies(inner))
    elif isinstance(value, list):
        for inner in value:
            found.extend(replies(inner))
    return found


def turn(messages: list) -> dict:
    work = about(messages)
    target = work.get("object") or ""
    rule = work.get("rule") or (work.get("flag") or {}).get("rule")
    done = results(messages)
    # How many turns of tool calls it has made on this piece of work.
    step = sum(1 for m in messages if m.get("role") == "assistant" and m.get("tool_calls"))
    key = f"showcase-{rule or 'reply'}-{target}"

    if work.get("what_changed") and target.startswith("OrderLine/"):
        # A reply came back on a line it asked about.
        if step == 0:
            return calls(("read", {"object": target, "parts": ["history"]}))
        if step == 1:
            latest = (replies(done[-1]) or [None])[-1]
            text = json.dumps((latest or {}).get("text") or "")
            found = DATE.search(text)
            if not found:
                return say("The supplier answered without a delivery date, so there's nothing to record.")
            args = {"object": target, "action": "record_supplier_date", "params": {"new_date": found.group(1)}, "reason": "The supplier's reply to our request gives a delivery date.", "key": key}
            return calls(("run_action", args))
        return say(outcome(done[-1], "record the date the supplier gave"))

    if rule == "below_reorder_point":
        if step == 0:
            fields = ["supplier", "supplier.active", "supplier.preferred", "average_lead_time_days", "standard_price"]
            return calls(
                ("compute", {"object": target, "function": "short_of_reorder_point"}),
                ("query", {"type": "SupplyOption", "filter": f'part == record("{target}")', "fields": fields, "limit": 100}),
            )
        if step == 1:
            short = number(done[0].get("value"))
            option = chosen(done[1].get("records") or [])
            if not short or short <= 0:
                return say("Nothing is short any more, so there's nothing to order.")
            if not option:
                return say("No active supplier holds terms for this part, so I left it for a person.")
            args = {
                "object": target,
                "action": "draft_purchase_order",
                "params": {"supply_option": option["object"], "quantity": math.ceil(short)},
                "reason": "It's below its reorder point, and this is the active supplier its use_when picks.",
                "key": key,
            }
            return calls(("run_action", args))
        if step == 2:
            order = made_order(done[-1])
            if order and done[-1].get("state") == "done":
                return calls(("run_action", {"object": order, "action": "send_purchase_order", "reason": "The draft is made, within what may go without a person.", "key": f"{key}-send"}))
            return say(outcome(done[-1], "draft an order for what's short"))
        return say(outcome(done[-1], "send the order I drafted to its supplier"))

    if rule == "not_sent" and target.startswith("PurchaseOrder/"):
        if step == 0:
            return calls(("run_action", {"object": target, "action": "send_purchase_order", "reason": "A person approved this draft, so it goes to its supplier.", "key": key}))
        return say(outcome(done[-1], "send the order to its supplier"))

    if rule == "delivery_late" and target.startswith("OrderLine/"):
        if step == 0:
            return calls(("run_action", {"object": target, "action": "ask_supplier_for_date", "reason": "The goods are late, and we hold no date from the supplier.", "key": key}))
        return say(outcome(done[-1], "email the supplier for a delivery date"))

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
