"""Stripe, in test mode. Its API has no catalog to ask, so the entities are listed here.

The login is a secret key, or for a server on this machine, http://localhost:PORT?key=sk_test_...

A firm's billing: its customers, its subscriptions with what each brings in a month, its status and
when it renews, and its invoices. Stripe keeps a subscription's prices on its items, each billed every so many days,
weeks, months or years, so the monthly amount is worked out here, in the currency's smallest unit as Stripe counts
money, for a binding to divide. Canceled subscriptions are read too, so a churned customer is seen as one.

Read by what changed, a binding tracks `created`. The first read is whole, and notes Stripe's newest
event first. The next reads only what Stripe's events say changed since that event, each record as it is now. Stripe
keeps events for thirty days, so an older cursor has expired and the table is read whole again. A restricted key that
can't read events reads only records created since the last one it saw (`created[gte]`), and the binding's whole reads
catch what changed. A customer's `email_domain` is the part of its address after the `@`, in lower case, so a binding
can link it by domain where no client has the address itself.
"""

import json
import re
import urllib.parse
from pathlib import Path

from .base import TIME_NAME, Column, Connector, CursorExpired, Entity, call, path_part
from .rest import Field, RestError, _said, check_base_url, request_json, send, write_rows

API = "https://api.stripe.com"
SCHEMA = "v1"
PAGE = 100
WHEN = TIME_NAME

ENTITIES = {
    "customers": {
        "expand": ["data.tax_ids"],
        "fields": [
            Field("id", "string"),
            Field("name", "string"),
            Field("email", "string"),
            Field("email_domain", "string", "_email_domain"),
            Field("phone", "string"),
            Field("description", "string"),
            Field("created", WHEN),
            Field("currency", "string"),
            Field("balance", "int64"),
            Field("delinquent", "bool"),
            Field("address_city", "string", "address.city"),
            Field("address_country", "string", "address.country"),
            Field("tax_ids", "string", "tax_ids.data"),
            Field("metadata", "string"),
        ],
    },
    "invoices": {
        "fields": [
            Field("id", "string"),
            Field("number", "string"),
            Field("customer", "string"),
            Field("subscription", "string"),
            Field("status", "string"),
            Field("currency", "string"),
            Field("total", "int64"),
            Field("amount_due", "int64"),
            Field("amount_paid", "int64"),
            Field("amount_remaining", "int64"),
            Field("created", WHEN),
            Field("due_date", WHEN),
            Field("paid_at", WHEN, "status_transitions.paid_at"),
            Field("metadata", "string"),
        ],
    },
    "subscriptions": {
        # Every status, since Stripe leaves canceled ones out of a list unless it's asked for them.
        "params": [("status", "all")],
        "fields": [
            Field("id", "string"),
            Field("customer", "string"),
            Field("status", "string"),
            Field("currency", "string"),
            Field("created", WHEN),
            Field("canceled_at", WHEN),
            Field("cancel_at_period_end", "bool"),
            Field("renews_at", WHEN, "_renews_at"),
            Field("mrr", "int64", "_mrr"),
            Field("plan", "string", "_plan"),
            Field("interval", "string", "_interval"),
            Field("metadata", "string"),
        ],
    },
}

# What each entity's records are called in an event's `data.object.object`.
OBJECTS = {"customers": "customer", "invoices": "invoice", "subscriptions": "subscription"}
# The one column a binding reads Stripe's changes by.
TRACKED = "created"


def domain_of(email) -> str | None:
    """The part of an address after its `@`, in lower case, or none if it isn't an address."""
    if not isinstance(email, str) or email.count("@") != 1:
        return None
    domain = email.strip().rsplit("@", 1)[1].strip().lower().rstrip(".")
    return domain if re.fullmatch(r"[a-z0-9-]+(\.[a-z0-9-]+)+", domain) else None


def shaped(name: str, record: dict) -> dict:
    """A record as its columns read it: a subscription with its monthly amount, a customer with its address's domain."""
    if name == "subscriptions":
        return monthly(record)
    if name == "customers":
        return {**record, "_email_domain": domain_of(record.get("email"))}
    return record


# How many of each interval a month holds, on average.
PER_MONTH = {"day": 365.25 / 12, "week": 52.1775 / 12, "month": 1.0, "year": 1 / 12}


def monthly(subscription: dict) -> dict:
    """What a subscription brings in a month, in the smallest unit of its currency, from its items' prices and
    quantities: a yearly price is a twelfth of itself a month, a weekly one about 4.35 times. A price billed by use,
    which has no amount until it's used, counts as nothing. With it, when the subscription renews (Stripe has moved
    this from the subscription to its items, so either is read), its plan's name and how often it's billed."""
    items = ((subscription.get("items") or {}).get("data")) or []
    total = 0.0
    plan = interval = None
    renews = subscription.get("current_period_end")
    for item in items:
        price = item.get("price") or item.get("plan") or {}
        recurring = price.get("recurring") or {}
        every = recurring.get("interval") or price.get("interval")
        count = recurring.get("interval_count") or price.get("interval_count") or 1
        amount = price.get("unit_amount")
        if amount is None:
            amount = price.get("amount")
        if amount is not None and every in PER_MONTH:
            total += float(amount) * float(item.get("quantity") or 1) * PER_MONTH[every] / float(count)
        product = price.get("product") if isinstance(price.get("product"), str) else None
        plan = plan or price.get("nickname") or price.get("lookup_key") or product
        interval = interval or (f"{count} {every}" if every and count != 1 else every)
        renews = renews or item.get("current_period_end")
    return {**subscription, "_mrr": round(total) if items else None, "_plan": plan, "_interval": interval, "_renews_at": renews}


# What can be written, and where. A name in braces comes from the parameters, and the rest go in the body, under the
# name given beside the path, if one is, such as the account number Sepia's samples keep in a customer's metadata.
OPERATIONS = {
    "mark_uncollectible": ("invoices/{invoice_id}/mark_uncollectible", {}),
    "set_customer_email": ("customers/{customer_id}", {}),
    "set_customer_account_number": ("customers/{customer_id}", {"account_number": "metadata[account_number]"}),
}


class Stripe(Connector):
    def __init__(self, dsn: str):
        if dsn.startswith("http"):
            self.base = check_base_url(dsn)
            query = urllib.parse.parse_qs(urllib.parse.urlsplit(dsn).query)
            self.key = query.get("key", [""])[0]
        else:
            self.base = API
            self.key = dsn
        # Only test mode has been tried, and a test key can't touch real money or real customers. A key with
        # anything else in it would end up in an error message, so it's refused here without being repeated.
        if not re.fullmatch(r"(sk|rk)_test_\w+", self.key):
            raise RestError("this needs a Stripe test key, which starts with sk_test_ or rk_test_ and holds only letters, digits and underscores")

    def _get(self, path: str, params: list[tuple[str, str]]) -> dict:
        return request_json(f"{self.base}/v1/{path}", {"Authorization": f"Bearer {self.key}"}, params)

    def check(self) -> dict:
        self._get("customers", [("limit", "1")])
        return {"ok": True, "read_only": self.key.startswith("rk_")}

    def discover(self) -> list[Entity]:
        return [
            Entity(SCHEMA, name, [Column(f.name, str(f.type), f.name != "id") for f in entity["fields"]], ["id"])
            for name, entity in ENTITIES.items()
        ]

    def write(self, operation: str, params: dict, key: str) -> dict:
        if operation not in OPERATIONS:
            return {"outcome": "rejected", "message": f"the Stripe connector has no operation {operation}"}
        values = dict(params)
        path, named = OPERATIONS[operation]
        for name in re.findall(r"{(\w+)}", path):
            if name not in values:
                return {"outcome": "rejected", "message": f"{operation} needs {name}"}
            part = path_part(values.pop(name))
            if part is None:
                return {"outcome": "rejected", "message": f"{operation}'s {name} can't be . or .., so it wasn't sent"}
            path = path.replace(f"{{{name}}}", part)
        values = {named.get(name, name): value for name, value in values.items()}
        headers = {"Authorization": f"Bearer {self.key}", "Content-Type": "application/x-www-form-urlencoded", "Idempotency-Key": key}
        return send(f"{self.base}/v1/{path}", headers, urllib.parse.urlencode(values).encode())

    def _records(self, name: str, created_from: int | None = None):
        expand = [("expand[]", e) for e in ENTITIES[name].get("expand", [])]
        fixed = ENTITIES[name].get("params", []) + ([("created[gte]", str(created_from))] if created_from is not None else [])
        after = None
        while True:
            params = [("limit", str(PAGE))] + fixed + expand + ([("starting_after", after)] if after else [])
            page = self._get(name, params)
            records = page.get("data", [])
            yield from (shaped(name, r) for r in records)
            if not page.get("has_more") or not records:
                return
            after = records[-1]["id"]

    def read(self, schema: str, name: str, out: Path) -> int:
        self._entity(schema, name)
        return write_rows(self._records(name), ENTITIES[name]["fields"], out, self.limit)

    def _entity(self, schema: str, name: str):
        if schema != SCHEMA or name not in ENTITIES:
            raise LookupError(f"{schema}.{name} doesn't exist")

    def _events(self, params: list[tuple[str, str]]):
        """One page of Stripe's events, or none when the key can't read them, as a restricted key may not."""
        reply = call(f"{self.base}/v1/events?{urllib.parse.urlencode(params)}", headers={"Authorization": f"Bearer {self.key}"}, what="Stripe")
        if reply.status in (401, 403):
            return None
        if reply.status in (400, 404) and any(name == "ending_before" for name, _ in params):
            # Stripe no longer has the event the cursor names: it keeps them for thirty days.
            raise CursorExpired("Stripe no longer has the event the last read stopped at, so the table is read whole")
        if reply.status != 200:
            raise RestError(f"{reply.status} {_said(reply.status, reply.body)}")
        return reply.json("Stripe")

    def _newest_event(self) -> str | None:
        page = self._events([("limit", "1")])
        data = (page or {}).get("data") or []
        return data[0]["id"] if data else None

    def _changed_since(self, event: str, kind: str) -> tuple[list[str], str]:
        """The ids of the records of one kind that Stripe's events say changed after `event`, oldest change first, and
        the newest event seen. Stripe lists events newest first, so each page asks for those before the newest so far."""
        changed: list[str] = []
        newest = event
        while True:
            page = self._events([("limit", str(PAGE)), ("ending_before", newest)])
            if page is None:
                raise CursorExpired("this key can no longer read Stripe's events, so the table is read whole")
            events = page.get("data") or []
            for item in reversed(events):
                record = (item.get("data") or {}).get("object") or {}
                if record.get("object") == kind and isinstance(record.get("id"), str):
                    if record["id"] in changed:
                        changed.remove(record["id"])
                    changed.append(record["id"])
            if not events:
                return changed, newest
            newest = events[0]["id"]
            if not page.get("has_more"):
                return changed, newest

    def _current(self, name: str, ids: list[str]):
        """Each record as it is now. One that's gone, such as a deleted customer, is left out: a whole read removes it."""
        expand = [("expand[]", e) for e in ENTITIES[name].get("expand", [])]
        for record_id in ids:
            url = f"{self.base}/v1/{name}/{urllib.parse.quote(record_id, safe='')}" + (f"?{urllib.parse.urlencode(expand)}" if expand else "")
            reply = call(url, headers={"Authorization": f"Bearer {self.key}"}, what="Stripe")
            if reply.status == 404:
                continue
            if reply.status != 200:
                raise RestError(f"{reply.status} {_said(reply.status, reply.body)}")
            record = reply.json("Stripe")
            if record.get("deleted"):
                continue
            yield shaped(name, record)

    def changes(self, schema: str, name: str, out: Path, track: str, cursor: str | None) -> tuple[int, str | None]:
        """Reads by Stripe's events since the cursor's, or by `created[gte]` when the key can't read events. The cursor
        is {"event": the newest event read, or none, "created": the newest creation time read}."""
        self._entity(schema, name)
        if track != TRACKED:
            raise RestError(f"Stripe reads changes by `{TRACKED}`, not `{track}`: set the binding's incremental column to {TRACKED}")
        fields = ENTITIES[name]["fields"]
        newest_created = 0

        def seen(records):
            nonlocal newest_created
            for record in records:
                if isinstance(record.get("created"), int):
                    newest_created = max(newest_created, record["created"])
                yield record

        if cursor is None:
            # The newest event is noted before reading, so a change made while the table is read comes again next time.
            event = self._newest_event()
            rows = write_rows(seen(self._records(name)), fields, out, self.limit)
            return rows, json.dumps({"event": event, "created": newest_created or None})
        try:
            mark = json.loads(cursor)
            event, created = mark.get("event"), mark.get("created")
            if event is not None and not (isinstance(event, str) and re.fullmatch(r"evt_\w+", event)):
                raise ValueError
            if created is not None and not isinstance(created, int):
                raise ValueError
        except (ValueError, AttributeError):
            raise CursorExpired("the cursor isn't one Stripe's connector wrote, so the table is read whole") from None
        newest_created = created or 0
        if event:
            ids, event = self._changed_since(event, OBJECTS[name])
            rows = write_rows(seen(self._current(name, ids)), fields, out, self.limit)
        else:
            rows = write_rows(seen(self._records(name, created)), fields, out, self.limit)
            event = None
        return rows, json.dumps({"event": event, "created": newest_created or None})
