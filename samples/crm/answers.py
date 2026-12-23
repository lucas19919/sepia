"""The answer key for crm's master data showcase (SHOWCASE.md): what Sepia should show, worked out straight from the two
systems' own rows, never from Sepia. It reads sales and billing as seed.py does, with the same logins, and knows which
rows are one firm from the mark seed.py leaves on each, in a field the model doesn't read.

    export SEPIA_SOURCE_BILLING_DSN=... SEPIA_SOURCE_CRM_DSN=...
    python samples/crm/answers.py                                  # everything, as someone cleared for confidential reads it
    python samples/crm/answers.py --reader internal                # as someone cleared for internal: no public sector
    python samples/crm/answers.py --reviewed                       # once a person has merged every near match that's one firm
    python samples/crm/answers.py --agreeing SEPIA-2061,SEPIA-2062 # and the share of these firms whose addresses agree

It prints one JSON object. How Sepia treats two rows of one firm, which this follows:
- Rows that share an account number or an address are one customer, unless another key both hold disagrees, and then
  both wait in quarantine, so the firm has no customer record.
- Rows of one firm that share neither are two customers, until a person confirms they're one.
- A firm has a golden record where sales and billing hold the same account number, whatever else they say.
"""

import argparse
import json
import os
import sys
from collections import Counter, defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from seed import MARK, Billing, Crm  # noqa: E402


def rows(billing: Billing, crm: Crm) -> tuple[dict, dict]:
    """Each firm's sales row and billing row, by the firm seed.py marked them with."""
    contacts = defaultdict(list)
    for c in crm.records("Contact", ["Id", "AccountId", "Email", "EmailBouncedDate"]):
        if c.get("Email"):
            contacts[c["AccountId"]].append(c)
    sales = {}
    for a in crm.records("Account", ["Id", "Name", "AccountNumber", "Website", "Type", "Industry", "Description"]):
        if a.get("Website") != MARK or not (a.get("Description") or "").startswith("Sample firm "):
            continue
        first = min(contacts[a["Id"]], key=lambda c: c["Email"].lower(), default=None)
        sales[a["Description"].removeprefix("Sample firm ")] = {
            "name": a["Name"], "number": a.get("AccountNumber"), "segment": a.get("Type"), "industry": a.get("Industry"),
            "email": first["Email"].lower() if first else None, "bounced": bool(first and first.get("EmailBouncedDate")),
        }
    bills = {}
    for c in billing.seeded("customers"):
        metadata = c.get("metadata") or {}
        if "sample_firm" not in metadata:
            continue
        cents = c.get("balance") if c.get("currency") else None
        bills[metadata["sample_firm"]] = {
            "name": c.get("name"), "number": metadata.get("account_number"), "email": (c.get("email") or "").lower() or None,
            "balance": None if cents is None else cents / 100, "alike_to": metadata.get("alike_to"),
        }
    return sales, bills


def both(a, b) -> bool:
    return a is not None and b is not None


def records(s: dict | None, b: dict | None, reviewed: bool) -> tuple[int, bool]:
    """How many customer records a firm's rows make, and whether its one record has a golden record."""
    if s is None or b is None:
        return 1, False
    numbers, emails = both(s["number"], b["number"]), both(s["email"], b["email"])
    same_number = numbers and s["number"] == b["number"]
    same_email = emails and s["email"] == b["email"]
    if same_number or same_email:
        if (numbers and not same_number) or (emails and not same_email):
            return 0, False
        return 1, same_number
    return (1 if reviewed else 2), False


def answers(sales: dict, bills: dict, reader: str, reviewed: bool, agreeing: list[str]) -> dict:
    confidential = reader == "confidential"
    sees = lambda s: confidential or s is None or s["industry"] != "Government"  # noqa: E731
    golden = [(f, s, bills[f]) for f, s in sales.items() if f in bills and s["number"] is not None and s["number"] == bills[f]["number"]]
    golden = [g for g in golden if sees(g[1])]
    conflicts = [g for g in golden if both(g[1]["email"], g[2]["email"]) and g[1]["email"] != g[2]["email"]]
    customers = covered = unjoined = 0
    to_merge = []
    for f in sorted(set(sales) | set(bills)):
        s, b = sales.get(f), bills.get(f)
        if not sees(s):
            continue
        count, has_golden = records(s, b, reviewed)
        customers += count
        covered += 1 if count == 1 and has_golden else 0
        if s is not None and b is not None and count == 1 and not has_golden:
            unjoined += 1
        if s is not None and b is not None and not reviewed and count == 2:
            to_merge.append(sorted([s["name"], b["name"]]))
    to_reject = [sorted([sales[b["alike_to"]]["name"], b["name"]]) for f, b in sorted(bills.items()) if b["alike_to"] in sales and sees(sales[b["alike_to"]])]

    def money(values) -> float | None:
        return round(sum(values), 2) if confidential else None

    by_number = {s["number"]: (s, b) for _, s, b in golden}
    picked = [by_number[n] for n in agreeing if n in by_number]
    return {
        "reader": reader,
        "golden": len(golden),
        "golden_by_segment": dict(sorted(Counter(s["segment"] for _, s, _ in golden).items())),
        "balance_by_segment": {seg: money(b["balance"] or 0 for _, s, b in golden if s["segment"] == seg) for seg in sorted({s["segment"] for _, s, _ in golden})} if confidential else None,
        "customers": customers,
        "covered": covered,
        "coverage": round(100.0 * covered / customers, 2) if customers else None,
        "conflicts": len(conflicts),
        "at_stake": money(b["balance"] or 0 for _, _, b in conflicts),
        "winners": {s["number"]: ("billing" if s["bounced"] else "sales") for _, s, _ in conflicts},
        "unjoined": unjoined,
        "to_merge": sorted(to_merge),
        "to_reject": sorted(to_reject),
        "agreeing": round(100.0 * sum(1 for s, b in picked if s["email"] is not None and s["email"] == b["email"]) / len(picked), 2) if picked else None,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--reader", choices=["confidential", "internal"], default="confidential")
    parser.add_argument("--reviewed", action="store_true")
    parser.add_argument("--agreeing", default="", help="account numbers, separated by commas")
    args = parser.parse_args()
    try:
        billing, crm = Billing(os.environ["SEPIA_SOURCE_BILLING_DSN"]), Crm(os.environ["SEPIA_SOURCE_CRM_DSN"])
    except KeyError as e:
        print(f"set {e.args[0]}", file=sys.stderr)
        return 2
    sales, bills = rows(billing, crm)
    print(json.dumps(answers(sales, bills, args.reader, args.reviewed, [n for n in args.agreeing.split(",") if n])))
    return 0


if __name__ == "__main__":
    sys.exit(main())
