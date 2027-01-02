"""A Shopify shop's customers, orders, products and stock, from its GraphQL Admin API. The login is the shop's address
with an app's client ID and secret, or an access token, and it only goes to that shop:
    https://SHOP.myshopify.com?client_id=ID&client_secret=SECRET
    https://SHOP.myshopify.com?token=shpat_...
A binding tracks `updated_at`. What the app may not read isn't listed. Shopify gives an app only the last 60 days of
orders unless it has `read_all_orders`.
"""

import json
import re
import time
import urllib.parse
from dataclasses import dataclass
from pathlib import Path

from .base import TIME_NAME, Column, Connector, Entity, OwnError, Policy, call, own_address, sleep
from .rest import OVERLAP, Field, Newest, _pick, listed, write_rows

ENDING = ".myshopify.com"
SCHEMA = "shop"
# Shopify keeps a version for a year, and answers with its oldest one after that.
VERSION = "2026-10"
TRACKED = "updated_at"
PAGE = 100
# How many records inside another are asked for with it, such as an order's lines. The rest are asked for on their own.
INSIDE = 50
# Shopify gives at most 25,000 records for one query, however it's paged.
QUERY_LIMIT = 20_000
# The longest Sepia waits for Shopify's allowance to fill up again.
LONGEST_FILL = 60.0
PLAIN = re.compile(r"[A-Za-z0-9._~-]+")
SCOPES = "read_customers, read_orders, read_all_orders, read_products, read_inventory and read_locations"

# Access tokens given for a client ID and secret, which last a day, each with when it runs out.
_GIVEN: dict[tuple[str, str], tuple[str, float]] = {}


@dataclass
class Table:
    """What a table asks for: the query's list, and where each column sits in a record. `inside` names a list within each
    record whose own records are the rows, and `one` the query for a single one of them. A path starting with `^` is in
    the outer record."""

    root: str
    fields: list[Field]
    inside: str | None = None
    one: str | None = None
    given: str = ""
    links: tuple = ()


MONEY = ".shopMoney.amount"
# The kinds of column that need more than Shopify's own text: a list, and the number in an id.
LIST, NUMBER_IN_ID = "list", "gid"
STOCK = ("available", "on_hand", "committed", "incoming")
_id = Field("id", "string", "legacyResourceId")
_times = [Field("created_at", TIME_NAME, "createdAt"), Field(TRACKED, TIME_NAME, "updatedAt")]

TABLES = {
    "customers": Table("customers", [
        _id,
        Field("first_name", "string", "firstName"),
        Field("last_name", "string", "lastName"),
        Field("email", "string", "defaultEmailAddress.emailAddress"),
        Field("phone", "string", "defaultPhoneNumber.phoneNumber"),
        Field("company", "string", "defaultAddress.company"),
        Field("address", "string", "defaultAddress.address1"),
        Field("address_2", "string", "defaultAddress.address2"),
        Field("zip", "string", "defaultAddress.zip"),
        Field("city", "string", "defaultAddress.city"),
        Field("country", "string", "defaultAddress.countryCodeV2"),
        Field("orders", "int64", "numberOfOrders"),
        Field("spent", "double", "amountSpent.amount"),
        Field("currency", "string", "amountSpent.currencyCode"),
        Field("state", "string"),
        Field("note", "string"),
        Field("tags", LIST),
        *_times,
    ]),
    "orders": Table("orders", [
        _id,
        Field("name", "string"),
        Field("customer_id", "string", "customer.legacyResourceId"),
        Field("email", "string"),
        Field("payment_status", "string", "displayFinancialStatus"),
        Field("delivery_status", "string", "displayFulfillmentStatus"),
        Field("currency", "string", "currencyCode"),
        Field("total", "double", "currentTotalPriceSet" + MONEY),
        Field("subtotal", "double", "currentSubtotalPriceSet" + MONEY),
        Field("tax", "double", "currentTotalTaxSet" + MONEY),
        Field("shipping", "double", "currentShippingPriceSet" + MONEY),
        Field("discounts", "double", "currentTotalDiscountsSet" + MONEY),
        Field("refunded", "double", "totalRefundedSet" + MONEY),
        Field("outstanding", "double", "totalOutstandingSet" + MONEY),
        Field("po_number", "string", "poNumber"),
        Field("source", "string", "sourceName"),
        Field("note", "string"),
        Field("tags", LIST),
        Field("ship_to_zip", "string", "shippingAddress.zip"),
        Field("ship_to_city", "string", "shippingAddress.city"),
        Field("ship_to_country", "string", "shippingAddress.countryCodeV2"),
        Field("test", "bool"),
        Field("processed_at", TIME_NAME, "processedAt"),
        Field("cancelled_at", TIME_NAME, "cancelledAt"),
        Field("cancel_reason", "string", "cancelReason"),
        Field("closed_at", TIME_NAME, "closedAt"),
        *_times,
    ], links=(("customer_id", "customers"),)),
    "order_lines": Table("orders", [
        Field("id", NUMBER_IN_ID),
        Field("order_id", "string", "^legacyResourceId"),
        Field("product_id", "string", "product.legacyResourceId"),
        Field("variant_id", "string", "variant.legacyResourceId"),
        Field("sku", "string"),
        Field("title", "string"),
        Field("variant", "string", "variantTitle"),
        Field("quantity", "int64"),
        Field("current_quantity", "int64", "currentQuantity"),
        Field("unit_price", "double", "originalUnitPriceSet" + MONEY),
        Field("total", "double", "discountedTotalSet" + MONEY),
        Field(TRACKED, TIME_NAME, "^updatedAt"),
    ], inside="lineItems", one="order", links=(("order_id", "orders"), ("product_id", "products"), ("variant_id", "variants"))),
    "products": Table("products", [
        _id,
        Field("title", "string"),
        Field("description", "string"),
        Field("status", "string"),
        Field("vendor", "string"),
        Field("type", "string", "productType"),
        Field("tags", LIST),
        Field("stock", "int64", "totalInventory"),
        Field("published_at", TIME_NAME, "publishedAt"),
        *_times,
    ]),
    "variants": Table("productVariants", [
        _id,
        Field("product_id", "string", "product.legacyResourceId"),
        Field("inventory_item_id", "string", "inventoryItem.legacyResourceId"),
        Field("name", "string", "displayName"),
        Field("sku", "string"),
        Field("price", "double"),
        Field("compare_at_price", "double", "compareAtPrice"),
        Field("stock", "int64", "inventoryQuantity"),
        *_times,
    ], links=(("product_id", "products"),)),
    "stock": Table("inventoryItems", [
        Field("id", "string", "inventoryItem-location"),
        Field("inventory_item_id", "string", "^legacyResourceId"),
        Field("location_id", "string", "location.legacyResourceId"),
        Field("sku", "string", "^sku"),
        *(Field(name, "int64", f"quantities:{name}") for name in STOCK),
        Field(TRACKED, TIME_NAME, "updatedAt"),
    ], inside="inventoryLevels", one="inventoryItem", links=(("location_id", "locations"),)),
    "locations": Table("locations", [
        _id,
        Field("name", "string"),
        Field("address", "string", "address.address1"),
        Field("zip", "string", "address.zip"),
        Field("city", "string", "address.city"),
        Field("country", "string", "address.countryCode"),
        Field("active", "bool", "isActive"),
        *_times,
    ], given=", includeInactive: true"),
}
# Read whole each time: a change in stock doesn't change its item, and a shop has few locations.
WHOLE = ("stock", "locations")
SORTED = ("customers", "orders", "products", "productVariants", "locations")


class ShopifyError(OwnError):
    """Something went wrong with Shopify, in Sepia's own words. It never holds the login or what Shopify said."""


class NotAllowed(ShopifyError):
    """The app hasn't the scope for what was asked."""


class TooMuch(ShopifyError):
    """One query asked for more than Shopify gives at once."""


def selection(paths: list[str]) -> str:
    """The fields a query asks for, from where its columns sit: `a.b` and `a.c` are `a { b c }`."""
    tree: dict = {}
    for path in paths:
        if path.startswith("quantities:"):
            tree[f"quantities(names: {json.dumps(list(STOCK))})"] = {"name": {}, "quantity": {}}
            continue
        at = tree
        for part in path.split("."):
            at = at.setdefault(part, {})

    def written(level: dict) -> str:
        return " ".join(name + (f" {{ {written(inner)} }}" if inner else "") for name, inner in level.items())

    return written(tree)


def _value(record: dict, outer: dict, field: Field):
    path = field.path or field.name
    if path.startswith("^"):
        record, path = outer, path[1:]
    if path == "inventoryItem-location":
        return f"{outer.get('legacyResourceId')}-{_pick(record, 'location.legacyResourceId')}"
    if path.startswith("quantities:"):
        return next((q.get("quantity") for q in record.get("quantities") or [] if q.get("name") == path.partition(":")[2]), None)
    value = _pick(record, path)
    if value in (None, ""):
        return None
    if field.type == LIST:
        return listed(value)
    if field.type == NUMBER_IN_ID:
        return str(value).rsplit("/", 1)[-1].partition("?")[0]
    if field.type in ("int64", "double"):
        return (int if field.type == "int64" else float)(value)
    return str(value) if field.type == "string" else value


class Shopify(Connector):
    policy = Policy(rate_per_second=4, burst=4, max_attempts=5, incremental=True)

    def __init__(self, dsn: str):
        parts = urllib.parse.urlsplit(dsn.strip())
        self.base = own_address(f"{parts.scheme}://{parts.netloc}", ENDING, "Shopify")
        query = urllib.parse.parse_qs(parts.query)
        self.token, self.client, self.secret = ((query.get(name) or [""])[0] for name in ("token", "client_id", "client_secret"))
        if not self.token and not (self.client and self.secret):
            raise ShopifyError("the login needs the shop's address with an app's client_id and client_secret, or with a token")
        if any(part and not PLAIN.fullmatch(part) for part in (self.token, self.client, self.secret)):
            raise ShopifyError("the login holds characters a login can't. Check it was copied whole")
        self.wait = 0.0

    # Asking Shopify.

    def _access(self, renew: bool = False) -> str:
        """The login's own token, or one Shopify gives for the app's client ID and secret, which lasts a day."""
        if self.token:
            return self.token
        held = _GIVEN.get((self.base, self.client))
        if held and held[1] > time.time() + 60 and not renew:
            return held[0]
        form = {"grant_type": "client_credentials", "client_id": self.client, "client_secret": self.secret}
        reply = call(f"{self.base}/admin/oauth/access_token", "POST", {"Content-Type": "application/x-www-form-urlencoded", "Accept": "application/json"},
                     urllib.parse.urlencode(form).encode(), what="Shopify's sign-in", limit=1024 * 1024)
        if reply.status in (400, 401, 403, 404):
            raise ShopifyError("Shopify refused the login. Check the shop's address, the client ID and the secret, and that the app is installed in the shop and belongs to the same organization")
        given = reply.json("Shopify's sign-in") if reply.status == 200 else {}
        token = given.get("access_token") if isinstance(given, dict) else None
        if not isinstance(token, str) or not PLAIN.fullmatch(token):
            raise ShopifyError(f"Shopify's sign-in answered {reply.status} without a token. Try again later")
        _GIVEN[(self.base, self.client)] = (token, time.time() + float(given.get("expires_in") or 3600))
        return token

    def _ask(self, query: str, variables: dict, what: str) -> dict:
        """One query. Shopify answers most refusals with a 200 that says why, and gives each app an allowance that fills
        up again by the second. What it says when it refuses is never passed on: it can quote what it was sent."""
        body = json.dumps({"query": query, "variables": variables}).encode()
        renewed = False
        for _ in range(self.policy.max_attempts + 1):
            if self.wait:
                sleep(self.wait)
                self.wait = 0.0
            headers = {"X-Shopify-Access-Token": self._access(), "Content-Type": "application/json", "Accept": "application/json"}
            reply = call(f"{self.base}/admin/api/{VERSION}/graphql.json", "POST", headers, body, what="Shopify", limit=64 * 1024 * 1024, attempts=self.policy.max_attempts, limiter=self.limiter())
            if reply.status == 401 and not self.token and not renewed:
                renewed = True
                self._access(renew=True)
                continue
            if reply.status in (401, 403):
                raise ShopifyError("Shopify refused the login. Check the app is still installed in the shop, and give its token or secret again")
            if reply.status == 404:
                raise ShopifyError("Shopify refused the login: there's no shop at its address. Give the one ending in .myshopify.com")
            if reply.status != 200:
                raise ShopifyError(f"Shopify answered {reply.status} when asked for {what}. Try again later")
            answer = reply.json("Shopify")
            codes = self._refused(answer)
            self.wait = self._filling(answer, "THROTTLED" in codes)
            if "THROTTLED" in codes:
                continue
            if "MAX_COST_EXCEEDED" in codes:
                raise TooMuch(f"one record of {what} is more than Shopify gives at once, so {what} can't be read")
            if "ACCESS_DENIED" in codes:
                raise NotAllowed(f"the app may not read {what}. Give it the scopes {SCOPES}")
            if codes or not isinstance(answer.get("data"), dict):
                raise ShopifyError(f"Shopify couldn't answer when asked for {what}. Try again later")
            return answer["data"]
        raise ShopifyError("Shopify stayed busy, so Sepia stopped asking. Try again later")

    def _refused(self, answer) -> set[str]:
        """The codes of what went wrong, if anything did."""
        if not isinstance(answer, dict):
            return {"UNREADABLE"}
        errors = answer.get("errors") or []
        return {str((e.get("extensions") or {}).get("code") or "OTHER") if isinstance(e, dict) else "OTHER" for e in (errors if isinstance(errors, list) else [errors])}

    def _filling(self, answer: dict, throttled: bool) -> float:
        """How long until the allowance holds another query like this one."""
        cost = (answer.get("extensions") or {}).get("cost") or {}
        state = cost.get("throttleStatus") or {}
        rate = float(state.get("restoreRate") or 0)
        if not rate:
            return 2.0 if throttled else 0.0
        missing = float(cost.get("requestedQueryCost") or 0) - float(state.get("currentlyAvailable") or 0)
        return min(max(missing / rate, 1.0 if throttled else 0.0), LONGEST_FILL)

    # The connector's contract.

    def check(self) -> dict:
        self._ask("{ shop { name } }", {}, "the shop")
        return {"ok": True}

    def discover(self) -> list[Entity]:
        found = {}
        for name, table in TABLES.items():
            try:
                self._ask(self._query(table), {"first": 1}, name)
            except NotAllowed:
                continue
            found[name] = table
        if not found:
            raise NotAllowed(f"the app may not read anything Sepia reads. Give it the scopes {SCOPES}")
        return [
            Entity(SCHEMA, name, [Column(f.name, f.type, f.name != "id") for f in self._columns(name)], ["id"],
                   [{"columns": [column], "to": f"{SCHEMA}.{to}", "to_columns": ["id"]} for column, to in table.links if to in found])
            for name, table in found.items()
        ]

    def _columns(self, name: str) -> list[Field]:
        return [Field(f.name, "string" if f.type in (LIST, NUMBER_IN_ID) else f.type) for f in TABLES[name].fields]

    def _entity(self, schema: str, name: str):
        if schema != SCHEMA or name not in TABLES:
            raise LookupError(f"{schema}.{name} doesn't exist")

    def read(self, schema: str, name: str, out: Path) -> int:
        self._entity(schema, name)
        return write_rows(self._rows(name, None), self._columns(name), out, self.limit)

    def changes(self, schema: str, name: str, out: Path, track: str, cursor: str | None) -> tuple[int, str | None]:
        self._entity(schema, name)
        if name in WHOLE:
            raise ShopifyError(f"Shopify can't be asked what changed in {name}, so it's read whole: take the binding's incremental column out")
        if track != TRACKED:
            raise ShopifyError(f"Shopify reads changes by `{TRACKED}`, not `{track}`: set the binding's incremental column to {TRACKED}")
        newest = Newest(cursor, "Shopify")
        rows = write_rows(newest.see(self._rows(name, newest.since), TRACKED), self._columns(name), out, self.limit)
        return rows, newest.cursor()

    # Reading.

    def _paths(self, table: Table, outer: bool) -> list[str]:
        paths = [f.path or f.name for f in table.fields]
        if outer:
            return ["id", "legacyResourceId", *(p[1:] for p in paths if p.startswith("^"))] if table.inside else ["legacyResourceId", *paths]
        return ["location.legacyResourceId" if p == "inventoryItem-location" else p for p in paths if not p.startswith("^")]

    def _inside(self, table: Table, after: str = "") -> str:
        return f"{table.inside}(first: {INSIDE}{after}) {{ nodes {{ {selection(self._paths(table, False))} }} pageInfo {{ hasNextPage endCursor }} }}"

    def _query(self, table: Table) -> str:
        sort = ", sortKey: ID" if table.root in SORTED else ""
        asked = selection(self._paths(table, True)) + (f" {self._inside(table)}" if table.inside else "")
        return f"query($first: Int!, $after: String, $query: String) {{ {table.root}(first: $first, after: $after, query: $query{sort}{table.given}) {{ nodes {{ {asked} }} pageInfo {{ hasNextPage endCursor }} }} }}"

    def _rows(self, name: str, since):
        table = TABLES[name]
        for outer in self._records(name, table, since):
            for record in self._within(name, table, outer) if table.inside else (outer,):
                yield {f.name: _value(record, outer, f) for f in table.fields}

    def _records(self, name: str, table: Table, since):
        """Every record of a list, or those changed since a time, by id. It asks for fewer at once when Shopify says a
        page costs too much, and starts a new query before one reaches Shopify's limit."""
        changed = f"updated_at:>='{(since - OVERLAP).strftime('%Y-%m-%dT%H:%M:%SZ')}'" if since else ""
        query, page_size = self._query(table), PAGE
        search, after, given = changed, None, 0
        while True:
            try:
                page = self._ask(query, {"first": page_size, "after": after, "query": search or None}, name)[table.root]
            except TooMuch:
                if page_size == 1:
                    raise
                page_size = max(1, page_size // 2)
                continue
            yield from page["nodes"]
            given += len(page["nodes"])
            if not page["pageInfo"]["hasNextPage"]:
                return
            after = page["pageInfo"]["endCursor"]
            if given >= QUERY_LIMIT:
                beyond = f"id:>{page['nodes'][-1]['legacyResourceId']}"
                search, after, given = f"{changed} AND {beyond}" if changed else beyond, None, 0

    def _within(self, name: str, table: Table, outer: dict):
        """A record's inner records, the first of which came with it."""
        page = outer[table.inside]
        while True:
            yield from page["nodes"]
            if not page["pageInfo"]["hasNextPage"]:
                return
            query = f"query($id: ID!, $after: String) {{ {table.one}(id: $id) {{ {self._inside(table, ', after: $after')} }} }}"
            found = self._ask(query, {"id": outer["id"], "after": page["pageInfo"]["endCursor"]}, name)[table.one]
            if found is None:
                return
            page = found[table.inside]
