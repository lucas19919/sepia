"""The Stripe connector's billing against the fake Stripe in tests/fakes/apis.py: customers,
subscriptions with what each brings in a month, its status and when it renews, canceled ones included, and invoices
with their subscription. Only a test key is taken.

    cd connectors && py -3 -m unittest tests.test_stripe
"""

from __future__ import annotations

import importlib.util
import json
import os
import tempfile
import unittest
import urllib.request
from pathlib import Path
from unittest import mock

from sepia_connectors.rest import RestError
from sepia_connectors.stripe import Stripe, monthly

FAKE = Path(__file__).resolve().parents[2] / "tests" / "fakes" / "apis.py"


def _fake():
    spec = importlib.util.spec_from_file_location("fake_apis", FAKE)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def price(amount, interval, count=1, nickname=None):
    return {"unit_amount": amount, "nickname": nickname, "product": "prod_1", "recurring": {"interval": interval, "interval_count": count}}


class Billing(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        allowed = mock.patch.dict(os.environ, {"SEPIA_ALLOW_LOCAL_SERVICES": "1"})
        allowed.start()
        cls.addClassCleanup(allowed.stop)
        cls.port = _fake().serve()["stripe"]
        put = {
            "customers": [
                {"id": "cus_1", "name": "Kessler Bau", "email": "Anna@Kessler-Bau.de"},
                {"id": "cus_2", "name": "Vogt Design", "email": "hi@vogt.example"},
            ],
            "subscriptions": [
                {"id": "sub_1", "customer": "cus_1", "status": "active", "currency": "eur", "current_period_end": 1798761600,
                 "items": {"data": [{"quantity": 2, "price": price(4900, "month", nickname="Care")}, {"quantity": 1, "price": price(120000, "year")}]}},
                {"id": "sub_2", "customer": "cus_2", "status": "canceled", "currency": "eur", "canceled_at": 1767225600,
                 "items": {"data": [{"quantity": 1, "price": price(9000, "month", 3), "current_period_end": 1790000000}]}},
            ],
            "invoices": [{"id": "in_1", "customer": "cus_1", "subscription": "sub_1", "number": "A-1", "total": 19800, "status": "paid"}],
        }
        request = urllib.request.Request(f"http://127.0.0.1:{cls.port}/_put", data=json.dumps(put).encode(), method="POST")
        urllib.request.urlopen(request).read()
        cls.stripe = Stripe(f"http://127.0.0.1:{cls.port}?key=sk_test_fake")

    def rows(self, name: str) -> list[dict]:
        import pyarrow.parquet as pq

        with tempfile.TemporaryDirectory() as folder:
            out = Path(folder) / f"{name}.parquet"
            count = self.stripe.read("v1", name, out)
            table = pq.read_table(out).to_pylist()
        self.assertEqual(count, len(table))
        return table

    def test_subscriptions_say_what_they_bring_a_month_when_they_renew_and_canceled_ones_are_read_too(self):
        subs = {r["id"]: r for r in self.rows("subscriptions")}
        self.assertEqual(set(subs), {"sub_1", "sub_2"}, "a canceled subscription is read as well")
        # Two at 49.00 a month and one at 1,200.00 a year: 98.00 + 100.00.
        self.assertEqual(subs["sub_1"]["mrr"], 19800)
        self.assertEqual(subs["sub_1"]["plan"], "Care")
        self.assertEqual(subs["sub_1"]["interval"], "month")
        self.assertEqual(subs["sub_1"]["renews_at"].year, 2027)
        # Billed every three months: 90.00 / 3, and its renewal is on its item, as newer API versions keep it.
        self.assertEqual(subs["sub_2"]["mrr"], 3000)
        self.assertEqual(subs["sub_2"]["interval"], "3 month")
        self.assertIsNotNone(subs["sub_2"]["renews_at"])
        self.assertEqual(subs["sub_2"]["status"], "canceled")

    def test_customers_and_invoices_carry_what_links_them(self):
        customers = {r["id"]: r for r in self.rows("customers")}
        self.assertEqual(customers["cus_1"]["email"], "Anna@Kessler-Bau.de")
        invoices = self.rows("invoices")
        self.assertEqual((invoices[0]["customer"], invoices[0]["subscription"]), ("cus_1", "sub_1"))

    def test_a_price_billed_by_use_counts_as_nothing(self):
        self.assertEqual(monthly({"items": {"data": [{"quantity": 1, "price": {"unit_amount": None, "recurring": {"interval": "month"}}}]}})["_mrr"], 0)
        self.assertIsNone(monthly({"items": {"data": []}})["_mrr"])

    def test_only_a_test_key_is_taken_and_it_isnt_repeated(self):
        for key in ("sk_live_abc123", "pk_test_abc", "sk_test_ab;c"):
            with self.assertRaises(RestError) as caught:
                Stripe(f"http://127.0.0.1:{self.port}?key={key}")
            self.assertNotIn(key, str(caught.exception))
        self.assertTrue(self.stripe.check()["ok"])


if __name__ == "__main__":
    unittest.main()
