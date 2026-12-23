"""Puts a known story into Stripe test mode and a Salesforce developer org, one step at a time.

Each step is followed by a sync. The test runs the same steps against local servers shaped like the APIs,
so this script has been run, and what a sync should make of each step is checked in crates/worker/tests/merge.rs.

    export SEPIA_SOURCE_BILLING_DSN=sk_test_...
    export SEPIA_SOURCE_CRM_DSN="https://acme.my.salesforce.com?access_token=..."
    py -3 samples/crm/seed.py reset
    py -3 samples/crm/seed.py first

It only touches what it made: Stripe customers marked sepia_seed, and Salesforce accounts whose website is
seed.sepia.example. Stripe needs a test key, so real money and real customers can't be touched. Stripe won't
delete an invoice once it's finalised, so start from an empty test account, or clear its test data in the
Stripe dashboard before running this again. An invoice whose customer has gone waits in quarantine.
"""

import json
import sys
import urllib.parse
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "connectors"))

import os

from sepia_connectors.rest import RestError, request_json
from sepia_connectors.salesforce import VERSION, Salesforce
from sepia_connectors.stripe import Stripe

MARK = "seed.sepia.example"


class Billing:
    def __init__(self, dsn: str):
        self.connector = Stripe(dsn)

    def _headers(self) -> dict:
        return {"Authorization": f"Bearer {self.connector.key}", "Content-Type": "application/x-www-form-urlencoded"}

    def write(self, path: str, values: dict) -> dict:
        flat = {}
        for key, value in values.items():
            if isinstance(value, dict):
                flat.update({f"{key}[{k}]": v for k, v in value.items()})
            elif value is not None:
                flat[key] = value
        return request_json(f"{self.connector.base}/v1/{path}", self._headers(), data=urllib.parse.urlencode(flat).encode())

    @property
    def real(self) -> bool:
        return not self.connector.base.startswith("http://")

    def customer(self, **values) -> str:
        metadata = {"sepia_seed": "1", **values.pop("metadata", {})}
        # Real Stripe works a customer's currency out from its first invoice, and won't take one here. A
        # balance set before that lands in the account's currency, so it's left to the local server.
        if self.real:
            values.pop("currency", None)
            values.pop("balance", None)
        return self.write("customers", {**values, "metadata": metadata})["id"]

    def invoice(self, customer: str, **values) -> str:
        """Stripe works out an invoice's totals from its items, so the amount goes on as a line."""
        amount, currency = values.pop("total"), values.pop("currency")
        status = values.pop("status", "open")
        if not self.real:
            # The local server takes an invoice as it's told, because it has no billing logic.
            return self.write("invoices", {"customer": customer, "currency": currency, "total": amount, "status": status, "metadata": {"sepia_seed": "1"}, **values})["id"]
        draft = self.write("invoices", {"customer": customer, "currency": currency, "collection_method": "send_invoice", "days_until_due": 30, "auto_advance": "false", "metadata": {"sepia_seed": "1"}})
        self.write("invoiceitems", {"customer": customer, "invoice": draft["id"], "amount": amount, "currency": currency, "description": "Sample"})
        self.write(f"invoices/{draft['id']}/finalize", {"auto_advance": "false"})
        return draft["id"]

    def update(self, customer: str, **values):
        self.write(f"customers/{customer}", values)

    def seeded(self, entity: str):
        return [r for r in self.connector._records(entity) if (r.get("metadata") or {}).get("sepia_seed") == "1"]

    def delete_customer(self, customer: str):
        request = urllib.request.Request(f"{self.connector.base}/v1/customers/{customer}", headers=self._headers(), method="DELETE")
        urllib.request.urlopen(request, timeout=60).read()

    def find(self, email: str) -> dict:
        return next(r for r in self.seeded("customers") if r.get("email", "").lower() == email.lower())


class Crm:
    def __init__(self, dsn: str):
        self.connector = Salesforce(dsn)

    def _url(self, name: str, record: str = "") -> str:
        suffix = f"/{record}" if record else ""
        return f"{self.connector.base}/services/data/{VERSION}/sobjects/{name}{suffix}"

    def _headers(self) -> dict:
        return {**self.connector._headers(), "Content-Type": "application/json"}

    def create(self, name: str, **values) -> str:
        return request_json(self._url(name), self._headers(), data=json.dumps(values).encode())["id"]

    def _send(self, method: str, name: str, record: str, values: dict | None = None):
        data = json.dumps(values).encode() if values is not None else None
        request = urllib.request.Request(self._url(name, record), data=data, headers=self._headers(), method=method)
        urllib.request.urlopen(request, timeout=60).read()

    def update(self, name: str, record: str, **values):
        self._send("PATCH", name, record, values)

    def delete(self, name: str, record: str):
        self._send("DELETE", name, record)

    def records(self, name: str, fields: list[str]):
        class Named:
            def __init__(self, field):
                self.name = field

        return self.connector._records(name, [Named(f) for f in fields])

    def seeded_accounts(self):
        return [r for r in self.records("Account", ["Id", "AccountNumber", "Website"]) if r.get("Website") == MARK]

    def find(self, name: str) -> dict:
        return next(r for r in self.records("Account", ["Id", "Name", "Website"]) if r.get("Website") == MARK and r["Name"] == name)

    def contact_of(self, account: str) -> str:
        return next(r["Id"] for r in self.records("Contact", ["Id", "AccountId"]) if r.get("AccountId") == account)


def reset(billing: Billing, crm: Crm):
    for customer in billing.seeded("customers"):
        billing.delete_customer(customer["id"])
    for account in crm.seeded_accounts():
        crm.delete("Account", account["Id"])


def first(billing: Billing, crm: Crm):
    """Five firms in two systems, in the ways they really end up there."""
    account = lambda name, number=None, **more: crm.create("Account", Name=name, AccountNumber=number, Website=MARK, **more)
    contact = lambda account_id, email: crm.create("Contact", AccountId=account_id, LastName="Contact", Email=email)

    # Acme matches on both keys, and sales' name and phone win over billing's.
    acme = account("Acme Corp", "SEPIA-001", Type="Customer - Direct", Phone="+1 555 0100", BillingCountry="United States", Industry="Manufacturing", AnnualRevenue=1000000)
    contact(acme, "ana@acme.example")
    acme_billing = billing.customer(name="ACME CORPORATION", email="ANA@acme.example", phone="+1 555 9999", balance=125000, currency="usd", metadata={"account_number": "SEPIA-001"}, address={"country": "US"})
    crm.create("Opportunity", AccountId=acme, Name="Acme renewal", StageName="Negotiation/Review", Amount=50000, CloseDate="2027-03-31")
    billing.invoice(acme_billing, total=125000, currency="usd", number="INV-ACME-1", due_date=1798761600)

    # Bolt only matches on email, and billing fills what sales doesn't hold.
    bolt = account("Bolt Ltd")
    contact(bolt, "ben@bolt.example")
    bolt_billing = billing.customer(name="Bolt", email="ben@bolt.example", phone="+44 20 0000 0000", address={"country": "GB"}, currency="eur", balance=30000)
    billing.invoice(bolt_billing, total=30000, currency="eur", number="INV-BOLT-1")

    # Cog matches on its account number, but the emails disagree, so nothing's sure.
    cog = account("Cog Works", "SEPIA-003", Type="Customer - Channel")
    contact(cog, "cara@cog.example")
    cog_billing = billing.customer(name="Cog Works", email="accounts@cog.example", metadata={"account_number": "SEPIA-003"})
    billing.invoice(cog_billing, total=9900, currency="usd", number="INV-COG-1")

    # Dune is only in billing, and Evergreen only in sales.
    dune = billing.customer(name="Dune Inc", email="dan@dune.example", metadata={"account_number": "SEPIA-004"})
    billing.invoice(dune, total=4000, currency="usd", number="INV-DUNE-1")
    evergreen = account("Evergreen", "SEPIA-005", Type="Prospect", Industry="Agriculture")
    contact(evergreen, "eve@evergreen.example")
    crm.create("Opportunity", AccountId=evergreen, Name="Evergreen pilot", StageName="Prospecting", Amount=8000, CloseDate="2027-06-30")

    # Fern matches, and later loses one source and then the other.
    fern = account("Fern Co", "SEPIA-006", Type="Customer - Direct", Phone="+1 555 0606", Industry="Retail")
    contact(fern, "fay@fern.example")
    billing.customer(name="Fern", email="fay@fern.example", metadata={"account_number": "SEPIA-006"})

    # Gale is a chain: sales and one billing customer share a number, and that customer shares an email
    # with a second one, so all three are one record.
    account("Gale Partners", "SEPIA-007")
    billing.customer(name="Gale", email="gus@gale.example", metadata={"account_number": "SEPIA-007"})
    billing.customer(name="Gale duplicate", email="gus@gale.example")

    # Hale is a chain that disagrees: the middle customer matches both ends, but they hold two numbers.
    account("Hale Group", "SEPIA-008")
    billing.customer(name="Hale", email="hal@hale.example", metadata={"account_number": "SEPIA-008"})
    billing.customer(name="Hale other", email="hal@hale.example", metadata={"account_number": "SEPIA-009"})


def second(billing: Billing, crm: Crm):
    """What changes between syncs."""
    # Cog's email gets fixed, so it comes out of quarantine as one record.
    billing.update(billing.find("accounts@cog.example")["id"], email="cara@cog.example")
    # Dune turns out to be Evergreen, so two records become one.
    billing.update(billing.find("dan@dune.example")["id"], email="eve@evergreen.example", metadata={"account_number": "SEPIA-005"})
    # Bolt's contact changes, so rows that were one record now disagree.
    crm.update("Contact", crm.contact_of(crm.find("Bolt Ltd")["Id"]), Email="ben.new@bolt.example")
    # Fern's account is deleted in sales, while it stays in billing.
    crm.delete("Account", crm.find("Fern Co")["Id"])


def third(billing: Billing, crm: Crm):
    """Fern goes from billing too, so it has no rows left."""
    billing.delete_customer(billing.find("fay@fern.example")["id"])


def segment(billing: Billing, crm: Crm):
    """Acme moves to the channel segment in sales."""
    crm.update("Account", crm.find("Acme Corp")["Id"], Type="Customer - Channel")


def dispute(billing: Billing, crm: Crm):
    """Two customers say they won't pay, which billing notes on their invoices."""
    for email in ("ana@acme.example", "ben.new@bolt.example", "ben@bolt.example"):
        found = [c for c in billing.seeded("customers") if (c.get("email") or "").lower() == email]
        for customer in found:
            for invoice in billing.seeded("invoices"):
                if invoice["customer"] == customer["id"]:
                    billing.write(f"invoices/{invoice['id']}", {"metadata": {"disputed": "true"}})


def pay(billing: Billing, crm: Crm):
    """An invoice gets paid, in billing only, so what Sepia last read is out of date."""
    billing.write(f"invoices/{os.environ['SEPIA_SEED_INVOICE']}/pay", {"paid_out_of_band": "true"})


def billing_only(billing: Billing, crm: Crm):
    """Two customers who won't pay their invoices, for trying a write with no sales system."""
    tag = os.environ.get("SEPIA_SEED_TAG", "story")
    for name, amount in (("acme", 125000), ("bolt", 30000)):
        customer = billing.customer(name=f"{name} {tag}", email=f"{tag}-{name}@seed.sepia.example")
        invoice = billing.invoice(customer, total=amount, currency="usd", number=f"INV-{tag}-{name}")
        billing.write(f"invoices/{invoice}", {"metadata": {"sepia_seed": "1", "disputed": "true"}})


def near(billing: Billing, crm: Crm):
    """Near matches: firms in both systems whose rows don't match exactly, so they stay two records until a person
    confirms they're one, and one that only looks like another."""
    account = lambda name, number=None, **more: crm.create("Account", Name=name, AccountNumber=number, Website=MARK, **more)
    contact = lambda account_id, email: crm.create("Contact", AccountId=account_id, LastName="Contact", Email=email)

    # Nordkamm: the account numbers are written two ways and the emails differ, so the sync keeps two records, and
    # Sepia suggests they share an account number.
    nordkamm = account("Nordkamm GmbH", "NW-4410", Phone="+49 40 5550 1234", BillingCountry="Germany", Industry="Manufacturing")
    contact(nordkamm, "einkauf@nordkamm.example")
    nordkamm_billing = billing.customer(name="Nordkamm", email="billing@nordkamm.example", phone="+49 40 5550 1234", address={"country": "DE"}, currency="eur", balance=48000, metadata={"account_number": "nw 4410"})
    billing.invoice(nordkamm_billing, total=48000, currency="eur", number="INV-NORD-1")

    # Halvorsen: billing misspelt the name and holds no email or number, so only the names are alike.
    halvorsen = account("Halvorsen Shipping AS", BillingCountry="Norway")
    contact(halvorsen, "post@halvorsen.example")
    billing.customer(name="Halvorsen Shiping AS", address={"country": "NO"})

    # Kestrel Marine and Kestrel Mining look alike, but their emails say they're two firms, so nothing is suggested.
    kestrel = account("Kestrel Marine")
    contact(kestrel, "hello@kestrel-marine.example")
    billing.customer(name="Kestrel Mining", email="ops@kestrel-mining.example")


def three_apart(billing: Billing, crm: Crm):
    """Three firms with nothing in common yet."""
    crm.create("Account", Name="Ivy Holdings", Website=MARK)
    billing.customer(name="Ivy East")
    billing.customer(name="Ivy West")


def three_together(billing: Billing, crm: Crm):
    """All three turn out to be one firm, so they fold together in one sync."""
    crm.update("Account", crm.find("Ivy Holdings")["Id"], AccountNumber="SEPIA-010")
    for customer in billing.seeded("customers"):
        if customer["name"] in ("Ivy East", "Ivy West"):
            billing.update(customer["id"], metadata={"account_number": "SEPIA-010"})


# The master data showcase's story (SHOWCASE.md): a firm's customers in sales and billing, in the ways they really end
# up there. Each row is marked with the firm it belongs to, in a field the model doesn't read (an account's description,
# a customer's `sample_firm` metadata), so the answer key, answers.py, knows the truth the systems don't say.
FIRST_WORDS = (
    "Alder", "Basalt", "Cobalt", "Dunmore", "Ember", "Fjord", "Granite", "Heron", "Indigo", "Juniper", "Kingfisher",
    "Lantern", "Marigold", "Nimbus", "Obsidian", "Pelican", "Quarry", "Rosewood", "Saffron", "Tamarack", "Umber",
    "Vantage", "Willow", "Yarrow", "Zircon", "Aurora", "Bramble", "Cypress", "Driftwood", "Eider", "Foxglove",
    "Gannet", "Hawthorn", "Ironbark", "Jasper", "Kelp", "Larch", "Mistral", "Nettle", "Oriole", "Pumice", "Quill",
    "Rowan", "Sorrel", "Thistle", "Upland", "Verbena", "Wren", "Xenon", "Yew", "Zephyr", "Acacia", "Beacon",
    "Saltmarsh", "Dovetail", "Elmstead", "Fennel", "Gorse", "Hollyhock", "Isotope", "Jetstream", "Keystone", "Lupin",
    "Meridian", "Northgate", "Osprey", "Peregrine", "Quantum", "Redstart", "Sequoia", "Tundra", "Ultramarine",
    "Vireo", "Whinchat", "Yellowfin", "Zinnia", "Anvil", "Bluebell", "Corncrake", "Dewpoint", "Estuary", "Flint",
    "Glacier", "Harrier", "Inkwell", "Jackdaw", "Kittiwake", "Lichen", "Monsoon", "Nightjar", "Oakmoss", "Plover",
    "Quince", "Ridgeline", "Starling", "Topaz", "Uplift", "Vortex", "Woodlark", "Yardarm", "Zenith", "Albatross",
    "Brimstone", "Copperleaf", "Dragonet", "Equinox", "Fieldfare", "Greylag", "Halcyon", "Icefield",
)
SECOND_WORDS = ("Logistics", "Analytics", "Foods", "Engineering", "Health", "Robotics", "Textiles", "Energy", "Media", "Marine", "Software", "Pharma")
COUNTRIES = (("Germany", "DE"), ("United Kingdom", "GB"), ("United States", "US"), ("France", "FR"), ("Netherlands", "NL"), ("Sweden", "SE"), ("Norway", "NO"))
SEGMENTS = ("Customer - Direct", "Customer - Direct", "Customer - Channel", "Customer - Direct", "Customer - Channel", "Channel Partner / Reseller")
INDUSTRIES = ("Manufacturing", "Retail", "Healthcare", "Technology", "Transportation", "Energy", "Media")
# How many firms of each kind the story has, in this order. Of the firms whose emails disagree, these many have a sales
# address whose mail bounced, and these many clean ones are in the public sector, which the model raises to confidential.
# None of the public sector is in a conflict: a raised record stays above an internal reader even for the fields the
# model releases to the system that fixes it, so an agent couldn't write its fix.
KINDS = (("clean", 60), ("conflict", 20), ("near_number", 6), ("near_name", 4), ("alike", 3), ("prospect", 8), ("web", 5))
BOUNCED = 6
GOVERNMENT = {"clean": 8}


def firms() -> list[dict]:
    """The story's firms, the same every time: each with its kind, name, account number, segment, country and the
    addresses each system holds. A firm whose kind is `alike` is two firms, one in each system, with names alike."""
    out, words = [], iter(FIRST_WORDS)
    number = 2000
    for kind, count in KINDS:
        for i in range(count):
            number += 1
            word = next(words)
            n = len(out)
            name = f"{word} {SECOND_WORDS[n % len(SECOND_WORDS)]}"
            domain = name.lower().replace(" ", "-") + ".example"
            country, code = COUNTRIES[n % len(COUNTRIES)]
            firm = {
                "id": f"{n + 1:03d}", "kind": kind, "name": name, "number": f"SEPIA-{number}", "domain": domain,
                "segment": "Prospect" if kind == "prospect" else SEGMENTS[n % len(SEGMENTS)],
                "industry": "Government" if i < GOVERNMENT.get(kind, 0) else INDUSTRIES[n % len(INDUSTRIES)],
                "country": country, "code": code, "contact": f"{('ana', 'ben', 'cara', 'dev', 'eli', 'fay')[n % 6]}@{domain}",
                "balance": 0 if n % 7 == 0 else ((n * 7919) % 400) * 10000,
                "bounced": kind == "conflict" and i < BOUNCED,
            }
            if kind == "web":
                firm["number"] = f"WEB-{number}"
            out.append(firm)
    return out


def misspelt(name: str) -> str:
    """The name with one letter left out of its second word, as someone typing it fast would."""
    first, second = name.split(" ", 1)
    cut = len(second) // 2
    return f"{first} {second[:cut]}{second[cut + 1:]}"


def alike_name(name: str) -> str:
    """Another firm's name, one letter away from this one's."""
    first, second = name.split(" ", 1)
    return f"{first[:-1] if first.endswith('s') else first + 's'} {second}"


def story(billing: Billing, crm: Crm):
    """The master data showcase's customers, in both systems (SHOWCASE.md)."""
    for f in firms():
        kind = f["kind"]
        in_sales = kind != "web"
        in_billing = kind != "prospect"
        if in_sales:
            account = crm.create(
                "Account", Name=f["name"], AccountNumber=f["number"], Website=MARK, Type=f["segment"], Industry=f["industry"],
                BillingCountry=f["country"], Description=f"Sample firm {f['id']}",
            )
            # A firm whose billing address is newer keeps an old sales contact, whose mail bounced.
            email = f"old.contact@{f['domain']}" if f["bounced"] else f["contact"]
            bounced = "2026-10-01T09:00:00.000+0000" if f["bounced"] else None
            crm.create("Contact", AccountId=account, LastName="Contact", Email=email, EmailBouncedDate=bounced)
        if not in_billing:
            continue
        values = {
            "name": f["name"].upper(), "email": f["contact"], "currency": "usd", "balance": f["balance"],
            "address": {"country": f["code"]}, "metadata": {"account_number": f["number"], "sample_firm": f["id"]},
        }
        if kind == "conflict":
            # Billing writes to the firm's accounts desk, which sales doesn't know, or, where sales' mail bounced, to its
            # finance team, which is right.
            values["email"] = f"{'finance' if f['bounced'] else 'accounts'}@{f['domain']}"
        elif kind == "near_number":
            # The account number typed another way, and no address: the sync can't tell it's the same firm.
            values["email"] = None
            values["metadata"]["account_number"] = f["number"].lower().replace("-", " ")
        elif kind == "near_name":
            # Typed by hand, with the name misspelt and nothing else.
            values.update(name=misspelt(f["name"]), email=None)
            values["metadata"].pop("account_number")
        elif kind == "alike":
            # A different firm, elsewhere, whose name is one letter away. Billing holds nothing else about it.
            other = COUNTRIES[(COUNTRIES.index((f["country"], f["code"])) + 2) % len(COUNTRIES)][1]
            values = {"name": alike_name(f["name"]), "currency": "usd", "balance": f["balance"], "address": {"country": other},
                      "metadata": {"sample_firm": f"{f['id']}b", "alike_to": f["id"]}}
        billing.customer(**values)


def later(billing: Billing, crm: Crm):
    """What changes in the sources after the showcase's fixes, for the boards to follow: payments come in, firms move
    segment in sales, a new firm signs in both systems, and someone in billing corrects one address by hand."""
    story_firms = {f["id"]: f for f in firms()}
    customers = {(c.get("metadata") or {}).get("sample_firm"): c for c in billing.seeded("customers")}
    accounts = {(a.get("Description") or "").removeprefix("Sample firm "): a for a in crm.records("Account", ["Id", "Website", "Description", "Type"]) if a.get("Website") == MARK}
    clean = [f for f in story_firms.values() if f["kind"] == "clean"]
    for f in clean[:12]:
        if f["id"] in customers:
            billing.update(customers[f["id"]]["id"], balance=f["balance"] // 4)
    for f in [f for f in clean if f["segment"] == "Customer - Direct"][:5]:
        crm.update("Account", accounts[f["id"]]["Id"], Type="Customer - Channel")
    account = crm.create("Account", Name="Icefield Freight", AccountNumber="SEPIA-2999", Website=MARK, Type="Customer - Direct", Industry="Transportation", BillingCountry="Sweden", Description="Sample firm 999")
    crm.create("Contact", AccountId=account, LastName="Contact", Email="ana@icefield-freight.example")
    billing.customer(name="ICEFIELD FREIGHT", email="ana@icefield-freight.example", currency="usd", balance=1500000, address={"country": "SE"}, metadata={"account_number": "SEPIA-2999", "sample_firm": "999"})
    contacts = {r["AccountId"]: (r.get("Email") or "").lower() for r in crm.records("Contact", ["AccountId", "Email"])}
    for f in story_firms.values():
        customer, account = customers.get(f["id"]), accounts.get(f["id"])
        if f["kind"] == "conflict" and customer and account and (customer.get("email") or "").lower() != contacts.get(account["Id"]):
            billing.update(customer["id"], email=contacts[account["Id"]])
            break


STEPS = {"reset": reset, "first": first, "second": second, "third": third, "near": near, "dispute": dispute, "pay": pay, "billing_only": billing_only, "three_apart": three_apart, "three_together": three_together, "segment": segment, "story": story, "later": later}
# These only touch billing, so they don't need a sales login.
BILLING_ONLY = ("pay", "billing_only")


def main():
    if len(sys.argv) != 2 or sys.argv[1] not in STEPS:
        print(f"usage: seed.py {'|'.join(STEPS)}", file=sys.stderr)
        return 2
    try:
        billing = Billing(os.environ["SEPIA_SOURCE_BILLING_DSN"])
        crm = None if sys.argv[1] in BILLING_ONLY else Crm(os.environ["SEPIA_SOURCE_CRM_DSN"])
    except KeyError as e:
        print(f"set {e.args[0]}", file=sys.stderr)
        return 2
    try:
        STEPS[sys.argv[1]](billing, crm)
    except (RestError, KeyError) as e:
        print(f"it failed: {e}", file=sys.stderr)
        return 1
    print(f"done: {sys.argv[1]}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
