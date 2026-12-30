"""Stands in for the agents' model in the screening showcase (SHOWCASE.md), as an OpenAI-compatible endpoint that
answers the same way every time: it adds up exposed owners' stakes by company, and opens one piece of work on each
shipment where they come to half. A second run finds it by its title. Any other endpoint can take its place.

    python samples/maritime/showcase/model.py     # prints {"port": port}, and runs until stdin closes
"""

import json
import sys
import threading
from collections import defaultdict
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TITLE = "Its vessel's owner answers to listed parties through stakes no rule adds up"


def tokens(text: str) -> int:
    return max(1, len(text) // 4)


def calls(*made: tuple) -> dict:
    return {"role": "assistant", "content": None, "tool_calls": [{"id": f"call_{n}", "type": "function", "function": {"name": name, "arguments": json.dumps(args)}} for n, (name, args) in enumerate(made)]}


def say(text: str) -> dict:
    return {"role": "assistant", "content": text}


def question(messages: list) -> str:
    return next((m.get("content") or "" for m in messages if m.get("role") == "user"), "")


def replies(messages: list) -> list:
    """Each tool reply so far, in order, as Sepia sends it: its reference, and its result or error."""
    out = []
    for m in messages:
        if m.get("role") == "tool":
            try:
                given = json.loads(m.get("content") or "{}")
            except ValueError:
                given = {}
            out.append(given if isinstance(given, dict) else {})
    return out


def object_of(value) -> str | None:
    if isinstance(value, dict):
        return value.get("object")
    return value if isinstance(value, str) else None


def number(value) -> float:
    if isinstance(value, dict):
        value = value.get("amount", value.get("value"))
    try:
        return float(value)
    except (TypeError, ValueError):
        return 0.0


def controlled_in_aggregate(stakes: list) -> list:
    """The companies whose exposed owners hold half or more between them, though none alone does, each with the owner
    of the largest of those stakes."""
    held, largest = defaultdict(float), {}
    for record in stakes:
        fields = record.get("fields") or {}
        company, owner, percent = object_of(fields.get("company")), object_of(fields.get("owner")), number(fields.get("percent"))
        if not company or not owner:
            continue
        held[company] += percent
        if company not in largest or percent > largest[company][1]:
            largest[company] = (owner, percent)
    return sorted((company, largest[company][0]) for company, total in held.items() if total >= 50 and largest[company][1] < 50)


def turn(messages: list) -> dict:
    if "standing goal" not in question(messages):
        return say("This isn't work I know how to do, so I left it.")
    done = replies(messages)
    step = sum(1 for m in messages if m.get("role") == "assistant" and m.get("tool_calls"))
    if step == 0:
        return calls(("query", {
            "type": "Shareholding",
            "filter": "is_current && owner.exposed == true && company.exposed != true",
            "fields": ["percent", "owner", "company"],
            "limit": 500,
        }))
    stakes_call = done[0]
    companies = controlled_in_aggregate((stakes_call.get("result") or {}).get("records") or [])
    if step == 1:
        if not companies:
            return say("No company answers to exposed owners except through a single stake, which the rules catch already. Nothing new.")
        return calls(*[("query", {
            "type": "Shipment",
            "filter": f'in_last_12_months && sanctions_hit != true && (vessel.registered_owner == record("{c}") || vessel.manager == record("{c}") || vessel.operator == record("{c}"))',
            "fields": ["vessel", "loaded_on"],
            "limit": 50,
        }) for c, _ in companies])
    found = []  # (shipment, owner to reach, the shipments read's reference)
    for (company, owner), read in zip(companies, done[1:1 + len(companies)]):
        for record in (read.get("result") or {}).get("records") or []:
            found.append((record["object"], owner, read.get("call")))
    if step == 2:
        if not found:
            return say("The companies held that way carried none of our recent cargo that isn't a hit already. Nothing new.")
        return calls(*[("path", {"from": shipment, "to": owner}) for shipment, owner, _ in found])
    paths = done[1 + len(companies):1 + len(companies) + len(found)]
    if step == 3:
        return calls(*[("open_work", {
            "object": shipment,
            "title": TITLE,
            "note": "The listed parties' stakes in the vessel's owner add up to control, though no single stake does, so no rule flags it. The stakes, the shipment and the path are attached.",
            "evidence_calls": [ref for ref in (stakes_call.get("call"), shipments_ref, path.get("call")) if ref],
        }) for (shipment, _, shipments_ref), path in zip(found, paths)])
    opened = done[-len(found):] if found else []
    new = sum(1 for o in opened if (o.get("result") or {}).get("work") and not (o.get("result") or {}).get("already_open"))
    again = sum(1 for o in opened if (o.get("result") or {}).get("already_open"))
    if new and not again:
        return say("I opened a piece of work on each shipment exposed through stakes that add up to control, with the path that shows it.")
    if again and not new:
        return say("I found the same again, already open, so I added a note to it rather than open it twice. Nothing new.")
    return say("I opened work on what's new, and noted what I found again on the work already open.")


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
        sent, written = json.dumps(messages) + json.dumps(body.get("tools") or []), json.dumps(message)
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
