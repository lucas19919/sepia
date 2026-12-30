"""The unseen sample's made-up customers, paying their overdue invoices for the order-to-cash showcase (SHOWCASE.md).

    python samples/unseen/showcase/customers.py --erp DSN --mail http://127.0.0.1:PORT [--days 90]

A customer whose reminder reached the mail server pays with a chance of 85%, 3 to 21 days later, and another of 50%, 20
to 90 days later. Each payment is written at once, dated on that day. The draw comes from the invoice's number, so the
same reminders always give the same payments.
"""

import argparse
import json
import os
import random
import re
import sys
import urllib.request
from datetime import date, timedelta

import psycopg

REMINDED = (0.85, 3, 21)
NOT_REMINDED = (0.50, 20, 90)
SUBJECT = re.compile(r"Payment reminder: invoice (\d+)")


def reminded(mail: str) -> set:
    """The invoices a reminder reached a customer about, from the subjects of what the mail server took."""
    with urllib.request.urlopen(f"{mail.rstrip('/')}/_sent", timeout=30) as answer:
        sent = json.load(answer)
    return {int(found.group(1)) for message in sent if (found := SUBJECT.search(message.get("subject") or ""))}


def payments(open_invoices: list, reminded_ones: set, days: int, today: date) -> list:
    """Each invoice that gets paid, with the day it's paid, within `days` of today."""
    paid = []
    for number, _amount in open_invoices:
        chance, earliest, latest = REMINDED if number in reminded_ones else NOT_REMINDED
        draw = random.Random(number)
        pays, after = draw.random() < chance, draw.randint(earliest, latest)
        if pays and after <= days:
            paid.append((number, today + timedelta(days=after)))
    return paid


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--erp", default=os.environ.get("SEPIA_SOURCE_ERP_DSN"), help="the order system's login, SEPIA_SOURCE_ERP_DSN by default")
    parser.add_argument("--mail", required=True, help="the fake mail server's address, such as http://127.0.0.1:8797")
    parser.add_argument("--days", type=int, default=90, help="how many days to move time on")
    args = parser.parse_args()
    if not args.erp:
        sys.exit("Give the order system's login with --erp, or set SEPIA_SOURCE_ERP_DSN.")
    today = date.today()
    reminded_ones = reminded(args.mail)
    with psycopg.connect(args.erp) as conn:
        open_invoices = conn.execute(
            "SELECT rgnr, betr_ct - bez_ct FROM rg_k WHERE sto_kz = '' AND bez_ct < betr_ct AND faell_dat < %s ORDER BY rgnr", (today,)
        ).fetchall()
        paid = payments(open_invoices, reminded_ones, args.days, today)
        with conn.cursor() as cur:
            cur.executemany("UPDATE rg_k SET bez_ct = betr_ct, bez_dat = %s WHERE rgnr = %s", [(day, number) for number, day in paid])
    numbers = {number for number, _ in open_invoices}
    paid_numbers = {number for number, _ in paid}
    print(json.dumps({
        "moved_days": args.days,
        "overdue": len(numbers),
        "reminded": len(numbers & reminded_ones),
        "paid_after_a_reminder": len(paid_numbers & reminded_ones),
        "paid_without_one": len(paid_numbers - reminded_ones),
    }))
    return 0


if __name__ == "__main__":
    sys.exit(main())
