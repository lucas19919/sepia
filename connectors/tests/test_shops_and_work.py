"""The Shopify, Jira and Snowflake connectors, against the fakes in tests/fakes.

    cd connectors && py -3 -m unittest tests.test_shops_and_work
"""

from __future__ import annotations

import importlib.util
import json
import os
import tempfile
import unittest
import urllib.request
from datetime import date, datetime
from pathlib import Path
from unittest import mock

from sepia_connectors import base, shopify
from sepia_connectors.base import CursorExpired, OwnError, step_of
from sepia_connectors.jira import Jira, words
from sepia_connectors.shopify import Shopify
from sepia_connectors.snowflake import Snowflake

FAKES = Path(__file__).resolve().parents[2] / "tests" / "fakes"


def _load(name: str):
    spec = importlib.util.spec_from_file_location(f"fake_{name}_work", FAKES / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _rows(out: Path) -> list[dict]:
    import pyarrow.parquet as pq

    return pq.read_table(out).to_pylist()


class Addresses(unittest.TestCase):
    def test_a_login_goes_only_to_the_systems_own_address_and_is_never_repeated(self):
        for connector, ending, login in ((Jira, "atlassian.net", "?user=mara&token=hunter2"), (Shopify, "myshopify.com", "?token=hunter2"), (Snowflake, "snowflakecomputing.com", "/SHOP?warehouse=W&token=hunter2")):
            connector(f"https://acme.{ending}{login}")
            for address in (f"http://acme.{ending}", f"https://{ending}", f"https://acme.{ending}.evil.example", f"https://evil{ending}", f"https://me:hunter2@acme.{ending}",
                            f"https://acme.{ending}:8443", f"https://evil.example#.{ending}", "https://169.254.169.254", f"https://evil.example\\.{ending}", f"ftp://acme.{ending}"):
                with self.subTest(address=address), self.assertRaises(OwnError) as caught:
                    connector(address + login)
                self.assertNotIn("hunter2", str(caught.exception))
            with mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": ""}), self.assertRaises(OwnError):
                connector(f"http://127.0.0.1:9{login}")


class Faked(unittest.TestCase):
    """A connector against its fake, allowed on this machine, and with waits that take no time."""

    fake = ""

    @classmethod
    def setUpClass(cls):
        cls.module = _load(cls.fake)
        cls.port = cls.module.serve()[cls.fake]

    def setUp(self):
        self.module.STATE.reset()
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.out = Path(folder.name) / "out.parquet"
        self.waited: list[float] = []
        for patch in (mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": "1", "SEPIA_CONNECTOR_RPS": "10000"}), mock.patch.object(base, "sleep", self.waited.append), mock.patch.object(shopify, "sleep", self.waited.append)):
            patch.start()
            self.addCleanup(patch.stop)

    def post(self, path: str, body: dict):
        request = urllib.request.Request(f"http://127.0.0.1:{self.port}{path}", data=json.dumps(body).encode(), method="POST")
        with urllib.request.urlopen(request) as reply:
            return json.loads(reply.read())


def _money(amount: str) -> dict:
    return {"shopMoney": {"amount": amount, "currencyCode": "EUR"}}


class TestShopify(Faked):
    fake = "shopify"

    def shop(self) -> Shopify:
        return Shopify(f"http://127.0.0.1:{self.port}?client_id=shop-fake-client&client_secret=shpss_fake_secret")

    def order(self, name: str, lines: int = 1, **more) -> dict:
        prices = {k: _money("119.00") for k in ("currentTotalPriceSet", "currentSubtotalPriceSet", "currentTotalTaxSet", "currentShippingPriceSet", "currentTotalDiscountsSet", "totalRefundedSet", "totalOutstandingSet")}
        return {"name": name, "currencyCode": "EUR", "tags": ["rush", "wholesale"], "customer": {"legacyResourceId": "7"}, "displayFinancialStatus": "PAID", "test": False, **prices,
                "lineItems": [{"id": f"gid://shopify/LineItem/{name[1:]}{n:03}", "sku": f"S-{n}", "title": "Slate", "quantity": n, "currentQuantity": n, "originalUnitPriceSet": _money("9.50"),
                               "discountedTotalSet": _money("19.00"), "product": None, "variant": {"legacyResourceId": "12"}} for n in range(1, lines + 1)], **more}

    def test_every_table_is_one_shopify_has_and_reads_as_its_types(self):
        self.post("/_put", {
            "orders": [self.order("#1", lines=120)],
            "customers": [{"firstName": "Anna", "defaultEmailAddress": {"emailAddress": "anna@kessler.example"}, "numberOfOrders": "3", "amountSpent": {"amount": "357.00", "currencyCode": "EUR"}, "tags": []}],
            "inventoryItems": [{"sku": "S-1", "inventoryLevels": [{"id": "gid://shopify/InventoryLevel/5?inventory_item_id=9", "updatedAt": "2026-01-02T00:00:00Z", "location": {"legacyResourceId": "44"},
                                                                 "quantities": [{"name": "available", "quantity": 4}, {"name": "on_hand", "quantity": 6}]}]}],
        })
        tables = {e.name: e for e in self.shop().discover()}
        self.assertEqual(list(tables), list(shopify.TABLES))
        self.assertIn({"columns": ["order_id"], "to": "shop.orders", "to_columns": ["id"]}, tables["order_lines"].foreign_keys)
        for name in tables:
            self.shop().read("shop", name, self.out)
        self.shop().read("shop", "orders", self.out)
        order = _rows(self.out)[0]
        self.assertEqual((order["name"], order["total"], order["customer_id"], order["tags"], order["test"]), ("#1", 119.0, "7", "rush; wholesale", False))
        self.assertIsInstance(order["updated_at"], datetime)
        # An order's lines beyond the first 50 are asked for on their own.
        self.assertEqual(self.shop().read("shop", "order_lines", self.out), 120)
        line = _rows(self.out)[119]
        self.assertEqual((line["id"], line["order_id"], line["quantity"], line["unit_price"], line["product_id"], line["variant_id"]), ("1120", order["id"], 120, 9.5, None, "12"))
        self.shop().read("shop", "customers", self.out)
        self.assertEqual({k: _rows(self.out)[0][k] for k in ("email", "orders", "spent", "tags")}, {"email": "anna@kessler.example", "orders": 3, "spent": 357.0, "tags": None})
        self.shop().read("shop", "stock", self.out)
        self.assertEqual([(r["id"][-3:], r["location_id"], r["available"], r["on_hand"], r["incoming"]) for r in _rows(self.out)], [("-44", "44", 4, 6, None)])

    def test_what_changed_is_read_and_a_query_starts_again_before_shopifys_limit(self):
        ids = self.post("/_put", {"orders": [self.order(f"#{n}") for n in range(1, 131)]})["orders"]
        with mock.patch.object(shopify, "QUERY_LIMIT", 40):
            first = self.shop().read_changes("shop", "orders", self.out, "updated_at", None)
            self.assertEqual((first.rows, first.whole, len({r["id"] for r in _rows(self.out)})), (130, True, 130))
            self.assertEqual(first.cursor, "2026-01-06T10:00:00.000Z")
            self.assertTrue(any("id:>" in str(a["variables"]["query"]) for a in self.module.STATE.asked))
            self.post("/_touch", {"name": "orders", "id": ids[3], "change": {"displayFinancialStatus": "REFUNDED"}})
            second = self.shop().read_changes("shop", "orders", self.out, "updated_at", first.cursor)
        # The newest change read last time comes again, and is only written over.
        self.assertEqual({r["name"]: r["payment_status"] for r in _rows(self.out)}, {"#4": "REFUNDED", "#130": "PAID"})
        self.assertGreater(second.cursor, first.cursor)
        self.assertTrue(self.shop().read_changes("shop", "orders", self.out, "updated_at", "yesterday").expired)
        with self.assertRaises(OwnError):
            self.shop().read_changes("shop", "stock", self.out, "updated_at", None)

    def test_it_waits_signs_in_again_and_never_repeats_what_shopify_said(self):
        shop = self.shop()
        shop.check()
        self.post("/_expire", {})
        self.post("/_throttle", {"times": 2})
        self.post("/_put", {"locations": [{"name": "Lager", "address": {"city": "Ulm"}, "isActive": True}]})
        self.assertEqual(shop.read("shop", "locations", self.out), 1)
        self.assertEqual(len(self.waited), 2)
        self.post("/_deny", {"names": ["customers", "orders"]})
        self.assertEqual([e.name for e in shop.discover()], ["products", "variants", "stock", "locations"])
        for login, said in (("token=shpat_wrong", "refused the login"), ("client_id=shop-fake-client&client_secret=wrong", "refused the login")):
            shopify._GIVEN.clear()
            with self.assertRaises(OwnError) as caught:
                Shopify(f"http://127.0.0.1:{self.port}?{login}").check()
            self.assertIn(said, str(caught.exception))
            self.assertNotIn("wrong", str(caught.exception))
            self.assertEqual(step_of(caught.exception), "sign_in")


class TestJira(Faked):
    fake = "jira"

    def jira(self, token: str = "jira-fake-token") -> Jira:
        return Jira(f"http://127.0.0.1:{self.port}?user=mara%40example.com&token={token}")

    def issue(self, summary: str, **more) -> dict:
        text = {"type": "doc", "version": 1, "content": [{"type": "paragraph", "content": [{"type": "text", "text": "Press 3 "}, {"type": "mention", "attrs": {"text": "@Mara"}}]}, {"type": "paragraph", "content": [{"type": "text", "text": "is down"}]}]}
        return {"summary": summary, "description": text, "status": {"name": "To Do", "statusCategory": {"name": "New"}}, "assignee": {"accountId": "5b10a", "displayName": "Mara Lind"}, "labels": ["press", "urgent"],
                "components": [{"id": "1", "name": "Hall 2"}], "duedate": "2026-02-01", "timespent": 3600, **more}

    def test_issues_are_read_with_the_firms_own_fields_by_their_names(self):
        for number, name, schema in ((10010, "Größe (m²)", {"type": "number"}), (10011, "Customer", {"type": "option"}), (10012, "Customer", {"type": "string"}), (10013, "Sprint", {"type": "array", "items": "json"}),
                                     (10014, "Rank", {"type": "any", "custom": "com.pyxis.greenhopper.jira:gh-lexo-rank"}), (10015, "Summary", {"type": "string"})):
            self.post("/_field", {"id": f"customfield_{number}", "name": name, "schema": schema})
        self.post("/_put", {"issues": [self.issue("Press down", customfield_10010=84.5, customfield_10011={"id": "3", "value": "Kessler"}, customfield_10013=[{"id": 1, "name": "Week 5"}]), self.issue("Paper"), self.issue("Ink")]})
        tables = {e.name: e for e in self.jira().discover()}
        self.assertEqual(list(tables), ["issues", "projects", "users"])
        self.assertEqual([c.name for c in tables["issues"].columns][-5:], ["grosse_m2", "customer", "customer_10012", "sprint", "summary_10015"])
        self.assertEqual(self.jira().read("jira", "issues", self.out), 3)
        issue = _rows(self.out)[0]
        self.assertEqual({k: issue[k] for k in ("description", "status", "status_category", "project_id", "assignee_id", "labels", "components", "due_date", "seconds_spent", "grosse_m2", "customer", "sprint")}, {
            "description": "Press 3 @Mara\nis down", "status": "To Do", "status_category": "New", "project_id": "10000", "assignee_id": "5b10a", "labels": "press; urgent", "components": "Hall 2",
            "due_date": date(2026, 2, 1), "seconds_spent": 3600, "grosse_m2": 84.5, "customer": "Kessler", "sprint": "Week 5"})
        self.assertEqual(issue["created"], datetime(2026, 1, 1, 1))
        self.assertEqual((self.jira().read("jira", "projects", self.out), _rows(self.out)[0]["lead_id"]), (2, "5b10a"))
        self.assertEqual((self.jira().read("jira", "users", self.out), _rows(self.out)[1]["email"]), (2, None))
        self.assertIsNone(words({"type": "doc", "content": []}))

    def test_only_what_changed_is_read_whatever_the_persons_time_zone(self):
        ids = self.post("/_put", {"issues": [self.issue(f"Issue {n}") for n in range(5)]})
        first = self.jira().read_changes("jira", "issues", self.out, "updated", None)
        self.assertEqual((first.rows, first.cursor), (5, "2026-01-01T05:00:00.000Z"))
        self.post("/_touch", {"id": ids[0], "fields": {"status": {"name": "Done"}}})
        second = self.jira().read_changes("jira", "issues", self.out, "updated", first.cursor)
        self.assertEqual({r["summary"]: r["status"] for r in _rows(self.out)}, {"Issue 0": "Done", "Issue 4": "To Do"})
        self.assertEqual(second.cursor, "2026-01-01T06:00:00.000Z")
        with self.assertRaises(CursorExpired):
            self.jira().changes("jira", "issues", self.out, "updated", "2026")

    def test_a_login_jira_doesnt_know_is_an_error_and_never_an_empty_jira(self):
        self.post("/_put", {"issues": [self.issue("Press down")]})
        with self.assertRaises(OwnError) as caught:
            self.jira("hunter2").read("jira", "issues", self.out)
        self.assertEqual(step_of(caught.exception), "sign_in")
        self.assertNotIn("hunter2", str(caught.exception))
        self.post("/_deny", {"paths": ["users/search"]})
        issues = self.jira().discover()
        self.assertEqual([e.name for e in issues], ["issues", "projects"])
        self.assertFalse(any(link["to"] == "jira.users" for e in issues for link in e.foreign_keys))

    def test_a_page_given_twice_stops_the_read(self):
        self.post("/_put", {"issues": [self.issue(str(n)) for n in range(7)]})
        self.post("/_loop", {})
        with self.assertRaises(OwnError):
            self.jira().read("jira", "issues", self.out)


class TestSnowflake(Faked):
    fake = "snowflake"

    def snow(self, token: str = "snow-fake-token") -> Snowflake:
        return Snowflake(f"http://127.0.0.1:{self.port}/shop?warehouse=reporting&role=%22Reader%22&token={token}")

    def setUp(self):
        super().setUp()
        text = lambda *names: [(n, "text", None) for n in names]
        columns = [("ID", "NUMBER", "38", "0", "NO"), ("NAME", "TEXT", None, None, "YES"), ("AREA", "NUMBER", "10", "2", "YES"), ("DUE", "DATE", None, None, "YES"), ("PAID", "BOOLEAN", None, None, "YES"),
                   ("MORE", "VARIANT", None, None, "YES"), ("CHANGED", "TIMESTAMP_TZ", None, None, "YES"), ("SHAPE", "GEOGRAPHY", None, None, "YES")]
        self.module.STATE.answers = [
            ("SELECT CURRENT_USER()", text("U", "D"), [["SEPIA", "SHOP"]]),
            ("SELECT c.TABLE_SCHEMA", [*text("S", "T", "C", "K"), ("P", "fixed", 0), ("SC", "fixed", 0), *text("N")], [["PUBLIC", 'Orders "old"', *c] for c in columns]),
            ('SHOW PRIMARY KEYS IN DATABASE "SHOP"', text("schema_name", "table_name", "column_name", "key_sequence"), [["PUBLIC", 'Orders "old"', "ID", "1"]]),
            ("SELECT ROW_COUNT", [("ROW_COUNT", "fixed", 0)], [["5000"]]),
            ("SELECT TO_VARCHAR(CONVERT_TIMEZONE('UTC', MAX(\"CHANGED\"))", text("H"), [["2026-01-03 04:00:00.123456789"]]),
            ('SELECT "ID", "NAME"', [("ID", "fixed", 0), ("NAME", "text", None), ("AREA", "fixed", 2), ("DUE", "date", None), ("PAID", "boolean", None), ("MORE", "text", None), ("CHANGED", "timestamp_ntz", 9)],
             [[str(n), None, "84.50", "20485", "true", '{"a":1}', "1767412800.123456789"] for n in range(5)]),
        ]

    def test_a_table_is_read_in_parts_as_its_types_and_only_selected(self):
        self.module.STATE.running = 2
        [table] = self.snow().discover()
        self.assertEqual((table.name, table.keys, {c.name: c.type for c in table.columns}["ID"]), ('Orders "old"', ["ID"], "integer"))
        self.assertEqual(self.snow().read("PUBLIC", 'Orders "old"', self.out), 5)
        row = _rows(self.out)[4]
        self.assertEqual(row, {"ID": 4, "NAME": None, "AREA": 84.5, "DUE": date(2026, 2, 1), "PAID": True, "MORE": '{"a":1}', "CHANGED": datetime(2026, 1, 3, 4, 0, 0, 123456)})
        asked = self.module.STATE.asked
        self.assertTrue(all(a["statement"].split()[0] in ("SELECT", "SHOW") for a in asked))
        self.assertEqual({(a["database"], a["warehouse"], a["role"]) for a in asked}, {("SHOP", "REPORTING", "Reader")})
        self.assertIn('FROM "PUBLIC"."Orders ""old"""', asked[-1]["statement"])

    def test_changes_go_by_a_time_and_a_sample_comes_from_all_over(self):
        found = self.snow().read_changes("PUBLIC", 'Orders "old"', self.out, "CHANGED", "2026-01-02 00:00:00.000000000")
        self.assertEqual(found.cursor, "2026-01-03 04:00:00.123456789")
        last = self.module.STATE.asked[-1]
        self.assertEqual([b["value"] for b in last["bindings"].values()], [found.cursor, "2026-01-02 00:00:00.000000000"])
        self.assertNotIn("2026-01-02", last["statement"])
        self.assertTrue(self.snow().read_changes("PUBLIC", 'Orders "old"', self.out, "CHANGED", "1; DROP").expired)
        [taken] = self.snow().sample(self.out.parent, 100)
        self.assertIn("SAMPLE ROW (100 ROWS)", self.module.STATE.asked[-1]["statement"])
        self.assertEqual(taken["total"], 5000)

    def test_a_refused_token_and_a_query_that_fails_never_repeat_what_snowflake_said(self):
        self.assertEqual(self.snow().probe()["ok"], True)
        with self.assertRaises(OwnError) as caught:
            self.snow("hunter2").check()
        self.assertEqual(step_of(caught.exception), "sign_in")
        self.module.STATE.answers = []
        with self.assertRaises(OwnError) as failed:
            self.snow().check()
        self.assertIn("002003", str(failed.exception))
        for said in (str(caught.exception), str(failed.exception)):
            self.assertNotIn("hunter2", said)
            self.assertNotIn("snow-fake-token", said)


if __name__ == "__main__":
    unittest.main()
