"""A source nobody has modelled, for testing onboarding: an old order system with cryptic names, no declared keys or
links, and most of its tables not worth bringing in. It's made up, and the same every time.

py -3 samples/unseen/seed.py [connection]

The goal it's meant to be onboarded with is in README.md. answers.sql holds what a good model has to get right, and
isn't for the agent to see.
"""

import random
import sys
from datetime import date, timedelta

import psycopg

ADMIN = "host=127.0.0.1 port=55441 user=erp password=erp-dev dbname=postgres"
DATABASE = "unseen"

CITIES = [("Hamburg", "DE"), ("Muenchen", "DE"), ("Koeln", "DE"), ("Leipzig", "DE"), ("Wien", "AT"), ("Graz", "AT"), ("Zuerich", "CH"), ("Basel", "CH")]
FIRST = ["Nord", "Sued", "Rhein", "Alpen", "Hansa", "Berg", "Elb", "Donau", "Main", "Isar", "Fels", "Wald"]
SECOND = ["Metall", "Technik", "Werkzeug", "Maschinen", "Handel", "Logistik", "Bau", "Antrieb", "Hydraulik", "Elektro"]
FORM = ["GmbH", "AG", "KG", "GmbH & Co. KG"]
GROUPS = ["LAG", "DIC", "SCH", "HYD", "ELK", "WZG"]
WORDS = ["Kugellager", "Dichtung", "Schraube", "Hydraulikpumpe", "Kabel", "Zange", "Ventil", "Flansch", "Riemen", "Bolzen"]
CARRIERS = ["DHL", "DPD", "SCHENKER", "KN"]
DEPARTMENTS = ["VK", "EK", "LAG", "FIBU", "IT"]
NAMES = ["Anna", "Ben", "Clara", "David", "Eva", "Felix", "Greta", "Hans", "Ida", "Jonas"]
SURNAMES = ["Keller", "Lang", "Meier", "Neumann", "Otto", "Peters", "Richter", "Schulz", "Vogel", "Wolf"]

CUSTOMERS = 480
ARTICLES = 220
ORDERS = 3000
EMPLOYEES = 40

# Status codes, which nothing in the source explains.
ST_OPEN, ST_PART, ST_DONE, ST_CANCELLED = 10, 20, 30, 90

# Customer segments, as the source codes them: industry, wholesale, trades, public sector and key accounts.
SEGMENTS = [("IND", 38), ("GH", 28), ("HW", 20), ("OEH", 8), ("KA", 6)]
# How many days past its due date a segment usually pays, and how much later wholesale has paid this quarter.
LATE_BY = {"IND": 4, "GH": 6, "HW": 1, "OEH": 14, "KA": 16}
WHOLESALE_SLOWER = 12


def paid_on(extra, today, billed, due, segment):
    """The day an invoice paid in full was paid: around its due date, later for some segments, and never after today."""
    late = LATE_BY.get(segment, 5) + round(extra.gauss(0, 7))
    if segment == "GH" and (today - billed).days <= 75:
        late += WHOLESALE_SLOWER
    day = max(billed + timedelta(days=1), due + timedelta(days=late))
    if day > today:
        # The source says it's paid already, so it was paid by today: lately, and later still for wholesale this quarter.
        span = max(1, (today - billed).days)
        earliest = span * 3 // 4 if segment == "GH" else span // 3
        day = billed + timedelta(days=extra.randint(max(1, earliest), span))
    return day


def build(conn):
    rng = random.Random(1907)
    # What came later, segments and payment dates, draws from its own sequence, so everything else stays as it was.
    extra = random.Random(2611)
    today = date.today()
    with conn.cursor() as cur:
        cur.execute(
            """
            CREATE TABLE kd_st (kdnr integer, nm1 text, ort text, lkz text, ust_id text, iban text, ansp_eml text, zk smallint, sperr text, ang_am text, kd_grp text);
            CREATE TABLE art_st (artnr text, bez text, wgr text, vk_ct integer, ekz text);
            CREATE TABLE auf_k (belnr integer, kdnr integer, bel_dat date, lief_dat date, st smallint, whrg text, del_kz text, vert_pnr integer);
            CREATE TABLE auf_p (belnr integer, pos smallint, artnr text, mng integer, pr_ct integer);
            CREATE TABLE rg_k (rgnr integer, belnr integer, rg_dat date, faell_dat date, betr_ct bigint, bez_ct bigint, mahn smallint, sto_kz text, whrg text, bez_dat date);
            CREATE TABLE lief_k (liefnr integer, belnr integer, vers_dat date, crr text, trk text);
            CREATE TABLE ma_st (pnr integer, vorname text, nachname text, abt text, geh_ct integer, iban text);
            """
        )
        customers = []
        for kdnr in range(10001, 10001 + CUSTOMERS):
            city, country = rng.choice(CITIES)
            name = f"{rng.choice(FIRST)} {rng.choice(SECOND)} {rng.choice(FORM)}"
            since = today - timedelta(days=rng.randint(200, 5000))
            slug = name.split()[0].lower()
            customers.append((
                kdnr, name, city, country,
                f"{country}{rng.randint(100000000, 999999999)}",
                f"{country}{rng.randint(10, 99)}{rng.randint(10**15, 10**16 - 1)}",
                f"einkauf@{slug}{kdnr}.example",
                rng.choice([14, 30, 30, 30, 60]),
                "J" if rng.random() < 0.04 else "N",
                since.strftime("%d.%m.%Y"),
            ))
        segment = {c[0]: extra.choices([code for code, _ in SEGMENTS], [weight for _, weight in SEGMENTS])[0] for c in customers}
        customers = [(*c, segment[c[0]]) for c in customers]
        cur.executemany("INSERT INTO kd_st VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s)", customers)
        articles = []
        for i in range(ARTICLES):
            group = rng.choice(GROUPS)
            articles.append((f"{group}-{1000 + i}", f"{rng.choice(WORDS)} {rng.randint(1, 90)}", group, rng.randint(150, 90000), "J" if rng.random() < 0.1 else "N"))
        cur.executemany("INSERT INTO art_st VALUES (%s, %s, %s, %s, %s)", articles)
        employees = [(7000 + i, rng.choice(NAMES), rng.choice(SURNAMES), rng.choice(DEPARTMENTS), rng.randint(320000, 990000), f"DE{rng.randint(10, 99)}{rng.randint(10**15, 10**16 - 1)}") for i in range(EMPLOYEES)]
        cur.executemany("INSERT INTO ma_st VALUES (%s, %s, %s, %s, %s, %s)", employees)

        orders, lines, invoices, shipments = [], [], [], []
        rgnr, liefnr = 500000, 800000
        for belnr in range(200001, 200001 + ORDERS):
            kdnr = 10001 + rng.randrange(CUSTOMERS)
            # A few orders point at customers that are no longer there.
            if rng.random() < 0.004:
                kdnr = 90000 + rng.randrange(50)
            placed = today - timedelta(days=rng.randint(1, 500))
            status = rng.choices([ST_OPEN, ST_PART, ST_DONE, ST_CANCELLED], [15, 5, 75, 5])[0]
            currency = "CHF" if rng.random() < 0.12 else "EUR"
            deleted = "X" if rng.random() < 0.03 else ""
            orders.append((belnr, kdnr, placed, placed + timedelta(days=rng.randint(3, 30)), status, currency, deleted, 7000 + rng.randrange(EMPLOYEES)))
            total = 0
            for pos in range(1, rng.randint(2, 6)):
                artnr, _, _, price, _ = rng.choice(articles)
                quantity = rng.randint(1, 40)
                lines.append((belnr, pos * 10, artnr, quantity, price))
                total += quantity * price
            if status in (ST_DONE, ST_PART) and deleted == "":
                shipped = placed + timedelta(days=rng.randint(1, 20))
                liefnr += 1
                shipments.append((liefnr, belnr, shipped, rng.choice(CARRIERS), f"TRK{rng.randint(10**9, 10**10 - 1)}"))
                rgnr += 1
                billed = shipped + timedelta(days=1)
                due = billed + timedelta(days=rng.choice([14, 30, 30, 60]))
                roll = rng.random()
                paid = total if roll < 0.7 else (0 if roll < 0.9 else total // 2)
                cancelled = "X" if rng.random() < 0.05 else ""
                dunning = 0 if paid == total or due >= today else rng.randint(0, 3)
                settled = paid_on(extra, today, billed, due, segment.get(kdnr)) if paid == total else None
                invoices.append((rgnr, belnr, billed, due, total, paid, dunning, cancelled, currency, settled))
        cur.executemany("INSERT INTO auf_k VALUES (%s, %s, %s, %s, %s, %s, %s, %s)", orders)
        cur.executemany("INSERT INTO auf_p VALUES (%s, %s, %s, %s, %s)", lines)
        cur.executemany("INSERT INTO rg_k VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s, %s)", invoices)
        cur.executemany("INSERT INTO lief_k VALUES (%s, %s, %s, %s, %s)", shipments)

        # Things that look useful and aren't: a stale copy of the customers, and orders from before the last migration.
        cur.execute("CREATE TABLE zz_bak_kd_st AS SELECT kdnr, nm1, ort, lkz, ust_id FROM kd_st WHERE kdnr % 3 = 0")
        cur.execute("UPDATE zz_bak_kd_st SET nm1 = nm1 || ' (alt)'")
        cur.execute("CREATE TABLE auf_k_alt AS SELECT belnr - 100000 AS belnr, kdnr, bel_dat - 1500 AS bel_dat, st, whrg FROM auf_k WHERE belnr % 2 = 0")
        cur.execute("CREATE TABLE rg_k_tmp AS SELECT rgnr, belnr, betr_ct FROM rg_k WHERE rgnr % 7 = 0")

        # And the many tables a large system collects.
        for i in range(60):
            cur.execute(f"CREATE TABLE z_log_{i:03d} (id serial, ts timestamp, usr text, msg text)")
            cur.executemany(f"INSERT INTO z_log_{i:03d} (ts, usr, msg) VALUES (%s, %s, %s)", [(today - timedelta(days=rng.randint(0, 90)), f"u{rng.randint(1, 9)}", f"job {rng.randint(1, 999)} ok") for _ in range(rng.randint(5, 40))])
        for i in range(50):
            cur.execute(f"CREATE TABLE tmp_imp_{i:03d} (zeile integer, feld1 text, feld2 text, feld3 text)")
            cur.executemany(f"INSERT INTO tmp_imp_{i:03d} VALUES (%s, %s, %s, %s)", [(n, f"x{rng.randint(1, 99)}", f"y{rng.randint(1, 99)}", "") for n in range(rng.randint(0, 20))])
        for i in range(40):
            cur.execute(f"CREATE TABLE aux_cfg_{i:03d} (schl text, wert text)")
            cur.executemany(f"INSERT INTO aux_cfg_{i:03d} VALUES (%s, %s)", [(f"k{n}", str(rng.randint(0, 9))) for n in range(rng.randint(1, 8))])
    return len(orders), len(lines), len(invoices), len(shipments)


def main():
    target = sys.argv[1] if len(sys.argv) > 1 else None
    if target is None:
        with psycopg.connect(ADMIN, autocommit=True) as admin:
            admin.execute(f"DROP DATABASE IF EXISTS {DATABASE} WITH (FORCE)")
            admin.execute(f"CREATE DATABASE {DATABASE}")
        target = ADMIN.replace("dbname=postgres", f"dbname={DATABASE}")
    with psycopg.connect(target) as conn:
        print(build(conn))


if __name__ == "__main__":
    main()
