"""AdventureWorks' suppliers, answering the requests for a delivery date that reached them by email, for the supply
chain showcase (SHOWCASE.md). It's the sample's behaviour, not Sepia's: it reads what the mail server took, as each
supplier's order desk would, and puts each supplier's reply in the purchasing inbox, as a reply to the message it
answers, which Sepia's outbox worker reads back over IMAP.

    python samples/adventureworks/showcase/suppliers.py --mail http://127.0.0.1:PORT

The suppliers are made up, and so is how they answer. Each draw comes from a hash, so the same requests always get the
same replies, and answers.sql (query 10) works out the same from the ERP:

- Three suppliers in four answer, chosen by their account number. The rest never do.
- Of the lines a supplier answers about, nine in ten get a delivery date, 3 to 30 days from today. The tenth gets an
  answer without one, which leaves nothing to record.

Time is moved, not waited for: every reply goes in at once, as if each supplier had answered within the week. `--mail`
is the fake mail server's own address (`tests/fakes/mail.py`), whose `GET /_sent` lists what it took and `POST /_receive`
puts a message in its inbox.
"""

import argparse
import hashlib
import json
import re
import sys
import urllib.request
from datetime import date, timedelta

SUBJECT = re.compile(r"Delivery date: order (\S+), part (\S+)")
ANSWERING = 75
DATED = 90


def draw(text: str) -> int:
    """A number from 0 to 99 for this text, the same as answers.sql works out with md5."""
    return int(hashlib.md5(text.encode()).hexdigest()[:7], 16) % 100


def answer(account: str, order: str, part: str, today: date) -> str | None:
    """What the supplier writes back about one line, or None if it never answers."""
    if draw(account.lower()) >= ANSWERING:
        return None
    line = draw(f"{order}/{part}")
    if line >= DATED:
        return f"Hello,\n\nWe're checking order {order} with our warehouse, and will come back to you.\n\nBest regards,\nOrder desk"
    arrives = today + timedelta(days=3 + line % 28)
    return f"Hello,\n\nThe {part} on order {order} will arrive on {arrives.isoformat()}.\n\nBest regards,\nOrder desk"


def http(method: str, url: str, body=None):
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(url, data, {"Content-Type": "application/json"}, method=method)
    with urllib.request.urlopen(request, timeout=30) as reply:
        return json.load(reply)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--mail", required=True, help="the fake mail server's address, such as http://127.0.0.1:8797")
    args = parser.parse_args()
    mail = args.mail.rstrip("/")
    today = date.today()
    asked, answered, dated, suppliers, answering = 0, 0, 0, set(), set()
    for message in http("GET", f"{mail}/_sent"):
        found = SUBJECT.search(message.get("subject") or "")
        if not found:
            continue
        asked += 1
        # Each supplier's order desk is its account number at suppliers.example.
        to = (message.get("to") or [""])[0]
        account = to.split("@")[0]
        suppliers.add(account)
        text = answer(account, found.group(1), found.group(2), today)
        if text is None:
            continue
        http("POST", f"{mail}/_receive", {
            "from": to,
            "to": message.get("from"),
            "subject": f"Re: {message.get('subject')}",
            "text": text,
            "in_reply_to": message.get("message_id"),
        })
        answered += 1
        answering.add(account)
        dated += 1 if re.search(r"\d{4}-\d{2}-\d{2}", text) else 0
    print(json.dumps({"asked": asked, "suppliers": len(suppliers), "answering": len(answering), "answered": answered, "with_a_date": dated}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
