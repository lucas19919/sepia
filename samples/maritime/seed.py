"""A second source nobody has modelled, in a business unrelated to samples/unseen: the system of a firm that charters
ships and trades cargo. Vessels change names and flags, companies own companies, and people own the top of the chain.
Cryptic names, no declared keys or links, dates partly as text, and most of its tables not worth bringing in. The
sanctions list is a second source: a file shaped like an OpenSanctions `targets.simple` export, in a folder of its own,
as a list vendor's daily download would be. The same list also goes into a database of its own, `maritime_lists`, which
answers.sql reads. It's made up, and the same every time, apart from dates, which count back from today.

py -3 samples/maritime/seed.py [--lists-folder DIR] [erp_connection lists_connection]
py -3 samples/maritime/seed.py --lists-only DIR      # only the list's file, and no database is touched

The list's folder is data/maritime/lists unless --lists-folder says otherwise.

The goal it's meant to be onboarded with is in README.md. answers.sql holds what a good model has to get right, and
isn't for the agent to see.
"""

import csv
import os
import random
import string
import sys
from datetime import date, datetime, timedelta
from pathlib import Path

import psycopg

ADMIN = "host=127.0.0.1 port=55441 user=erp password=erp-dev dbname=postgres"
DATABASE = "maritime"
LISTS_DATABASE = "maritime_lists"
LISTS_FOLDER = Path(__file__).resolve().parents[2] / "data" / "maritime" / "lists"
# The list's file, in the order OpenSanctions writes its columns.
LIST_FILE = "targets.simple.csv"
FILE_COLUMNS = ["id", "schema", "name", "aliases", "birth_date", "countries", "addresses", "identifiers", "sanctions", "phones", "emails",
                "program_ids", "dataset", "first_seen", "last_seen", "last_change"]
LIST_COLUMNS = """id text, schema text, name text, aliases text, birth_date text, countries text, addresses text, identifiers text,
                  sanctions text, program_ids text, phones text, emails text, dataset text, first_seen text, last_seen text, last_change text"""

VESSELS = 320          # every vessel the data vendor knows about
FLEET = 70             # the ones we charter
COMPANIES = 240
PEOPLE = 50
BOOKINGS = 950
PORT_CALLS = 4200
STS_EVENTS = 110
AIS_GAPS = 300
LIST_FILLERS = (70, 90, 60)  # vessels, companies and people on the sanctions list that have nothing to do with us

V_PREFIX = ["OCEAN", "SEA", "GOLDEN", "SILVER", "NORDIC", "PACIFIC", "ATLANTIC", "CAPE", "MARE", "GRAND", "EAGLE", "LUCKY", "ROYAL", "CORAL", "AMBER"]
V_SUFFIX = ["SPIRIT", "PRIDE", "VOYAGER", "DAWN", "FORTUNE", "HARMONY", "GLORY", "WIND", "WAVE", "TRADER", "LEADER", "PIONEER", "QUEEN", "SKY"]
V_TYPES = ["CT", "PT", "PT", "BC", "BC", "LPG"]
FLAGS = ["PA", "LR", "MH", "MT", "GR", "CY", "SG", "HK", "BS", "KM", "CM", "GA", "PW", "TG"]
MID = {"PA": 352, "LR": 636, "MH": 538, "MT": 248, "GR": 237, "CY": 209, "SG": 563, "HK": 477, "BS": 311, "KM": 616, "CM": 613, "GA": 626, "PW": 511, "TG": 671}
C_FIRST = ["Aegean", "Ionian", "Kastro", "Delos", "Hydra", "Naxos", "Corvus", "Meridian", "Polaris", "Orion", "Vega", "Altair", "Sirius", "Lyra", "Draco", "Halcyon", "Zephyr", "Calypso"]
C_SECOND = ["Shipping", "Maritime", "Navigation", "Tankers", "Shipmanagement", "Marine", "Bulk", "Holdings", "Carriers", "Ventures"]
C_FORM = ["Ltd", "Inc.", "S.A.", "LLC", "Co.", "Limited", "Corp."]
C_COUNTRY = ["CY", "GR", "MH", "LR", "PA", "AE", "SG", "HK", "TR", "IN"]
P_FIRST = ["Nikos", "Dimitra", "Eleni", "Yannis", "Sofia", "Andreas", "Maria", "Giorgos", "Anil", "Priya", "Mehmet", "Ayse", "Chen", "Wei", "Lars", "Ingrid"]
P_LAST = ["Papadakis", "Georgiou", "Konstantinou", "Michaelides", "Sharma", "Kapoor", "Yilmaz", "Demir", "Tan", "Lim", "Hansen", "Berg", "Andersen"]
L_VESSEL = ["ARGUN", "SVETLA", "DARYA", "PARVIN", "KAMA", "TAIGA", "YANTAR", "ZARYA", "SAHAR", "LEYLA", "ROVENA", "BOREAS", "KRASNY", "SOLVEIG"]
L_VESSEL_2 = ["", " 1", " 2", " II", " M", " PRIMA"]
L_COMPANY = ["Grovno", "Severo", "Kaspian", "Zarnitsa", "Belomor", "Tavrida", "Yugra", "Persis", "Amurtrans", "Volgamar", "Dariush", "Tabriz", "Ostrava"]
L_COMPANY_2 = ["Trading", "Shipping", "Energy", "Logistics", "Holding", "Petroleum", "Oil"]
L_COMPANY_3 = ["LLC", "FZE", "JSC", "Ltd", "OOO", "Co."]
L_FIRST = ["Sergei", "Dmitri", "Oleg", "Viktor", "Arash", "Reza", "Hossein", "Mikhail", "Yuri", "Nikolai", "Behnam", "Gennady"]
L_LAST = ["Kuznetsov", "Morozov", "Lebedev", "Novikov", "Karimi", "Tehrani", "Rostami", "Belov", "Zaitsev", "Orlovsky", "Fedorov", "Abbasi"]
LISTS = [("us_ofac_sdn", "US-OFAC-SDN", ["UKRAINE-EO13662", "RUSSIA-EO14024", "IRAN-EO13846"]),
         ("eu_fsf", "EU-FSF", ["EU-833/2014", "EU-269/2014"]),
         ("gb_hmt_sanctions", "GB-HMT", ["RUSSIA", "IRAN"]),
         ("un_sc_sanctions", "UN-SC", ["1718", "2231"])]
PORTS = [("NLRTM", "Rotterdam"), ("BEANR", "Antwerp"), ("DEHAM", "Hamburg"), ("SGSIN", "Singapore"), ("AEFJR", "Fujairah"), ("GRPIR", "Piraeus"),
         ("TRIST", "Istanbul"), ("EGPSD", "Port Said"), ("INMUN", "Mundra"), ("CNNGB", "Ningbo"), ("MYTPP", "Tanjung Pelepas"), ("MTMAR", "Marsaxlokk"),
         ("ESALG", "Algeciras"), ("USHOU", "Houston"), ("BRSSZ", "Santos"), ("NGLOS", "Lagos"), ("ZADUR", "Durban"), ("OMSOH", "Sohar")]
# Where each port is, as latitude and longitude.
WHERE = {"NLRTM": (51.95, 4.14), "BEANR": (51.26, 4.40), "DEHAM": (53.54, 9.97), "SGSIN": (1.26, 103.84), "AEFJR": (25.17, 56.36),
         "GRPIR": (37.94, 23.64), "TRIST": (41.01, 28.97), "EGPSD": (31.26, 32.30), "INMUN": (22.74, 69.70), "CNNGB": (29.87, 121.88),
         "MYTPP": (1.36, 103.55), "MTMAR": (35.84, 14.54), "ESALG": (36.13, -5.44), "USHOU": (29.73, -95.27), "BRSSZ": (-23.95, -46.33),
         "NGLOS": (6.44, 3.39), "ZADUR": (-29.87, 31.03), "OMSOH": (24.50, 56.62)}
CARGO = [("CRD", "Crude oil"), ("ULSD", "Diesel, ultra low sulphur"), ("NAP", "Naphtha"), ("FO380", "Fuel oil 380"), ("JET", "Jet fuel"),
         ("WHT", "Wheat"), ("CRN", "Corn"), ("COAL", "Thermal coal"), ("IORE", "Iron ore"), ("LPG", "Liquefied petroleum gas")]
RANKS = ["MST", "C/O", "2/O", "3/O", "C/E", "2/E", "3/E", "BSN", "AB", "OS", "COOK", "OLR"]


def imo(six: int) -> int:
    """A seven-digit IMO number whose last digit checks the first six, the way real ones do."""
    digits = [int(c) for c in f"{six:06d}"]
    return int(f"{six:06d}{sum(d * (7 - i) for i, d in enumerate(digits)) % 10}")


def text_date(d: date, shape: str) -> str:
    return d.strftime(shape) if d else ""


def write_list(folder: Path, entries) -> None:
    """Today's list as the list vendor's file, written whole and then put in place, so a sync never reads half of it."""
    folder.mkdir(parents=True, exist_ok=True)
    order = [c.split()[0] for c in LIST_COLUMNS.split(",")]
    part = folder / f".{LIST_FILE}.part"
    with open(part, "w", encoding="utf-8", newline="") as f:
        out = csv.writer(f, lineterminator=chr(10))
        out.writerow(FILE_COLUMNS)
        for entry in entries:
            row = dict(zip(order, entry))
            out.writerow([row[c] for c in FILE_COLUMNS])
    os.replace(part, folder / LIST_FILE)


def build(conn, lists, folder=None):
    """Makes the sample. Without `conn` and `lists`, no database is touched, and only the list's file is written."""
    rng = random.Random(4417)
    today = date.today()
    ago = lambda days: today - timedelta(days=days)

    def ident(prefix="NK-"):
        return prefix + "".join(rng.choice(string.ascii_letters + string.digits) for _ in range(12))

    # --- Vessels: the vendor's universe, of which we charter a few.
    used_imos, used_mmsi = set(), set()

    def new_imo():
        while True:
            n = imo(rng.randint(900000, 989999))
            if n not in used_imos:
                used_imos.add(n)
                return n

    def new_mmsi(flag):
        while True:
            n = MID[flag] * 1000000 + rng.randint(0, 999999)
            if n not in used_mmsi:
                used_mmsi.add(n)
                return n

    vessels = {}
    for vsl_id in range(100001, 100001 + VESSELS):
        flag = rng.choice(FLAGS)
        name = f"{rng.choice(V_PREFIX)} {rng.choice(V_SUFFIX)}" + (rng.choice(["", "", "", " II", " III", " 1"]))
        vessels[vsl_id] = dict(vsl_id=vsl_id, imo=new_imo(), mmsi=new_mmsi(flag), nm=name, flg=flag, typ=rng.choice(V_TYPES),
                               gt=rng.randint(8000, 160000), blt=rng.randint(1996, 2021), rown=None, mgr=None, opr=None)

    # The vessels the answer key is about. Each has a role, and nothing random touches them.
    A, B, C_, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R = (100117, 100134, 100152, 100163, 100171, 100188, 100203, 100219, 100228,
                                                             100236, 100241, 100250, 100257, 100263, 100271, 100278, 100284, 100290)
    planted_vessels = [A, B, C_, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R]
    vessels[A]["nm"] = "MARLIN STAR"
    vessels[B]["nm"] = "BLUE HERON"          # was KAPITAN ORLOV until 500 days ago
    vessels[C_]["nm"] = "AL NOUR"
    vessels[Q]["nm"] = "OCEAN GRACE"         # shares its name with a listed vessel, and nothing else
    fleet = planted_vessels + rng.sample([v for v in vessels if v not in planted_vessels], FLEET - len(planted_vessels))
    random_fleet = [v for v in fleet if v not in planted_vessels]
    strangers = [v for v in vessels if v not in planted_vessels]

    # --- Companies, people, and who owns whom.
    companies = {}
    planted_companies = {
        "C1117": ("Pontus Shipping Ltd", "MH", "MH-41277"),             # listed by registration number; owns D
        "C1164": ("Thalassa Navigation Inc.", "LR", ""),                # listed under a misspelt name; manages E
        "C1203": ("Korvex Holdings S.A.", "PA", "PA-2290341"),          # listed by registration number; owns F three steps down
        "C1032": ("Meltem Ventures Ltd", "CY", "HE 318842"),
        "C1219": ("Sardonyx Maritime Ltd", "CY", "HE 402217"),
        "C1076": ("Ionian Star Shipping Co.", "MH", "MH-55031"),        # registered owner of F
        "C1141": ("Belvedere Capital Ltd", "AE", "DMCC-77120"),         # under a listed person; operates G four levels down
        "C1188": ("Northgate Marine Holdings Ltd", "CY", "HE 377190"),
        "C1059": ("Selene Tankers Inc.", "MH", "MH-60412"),
        "C1222": ("Kestrel Ship Operations LLC", "AE", "DMCC-81533"),   # operator of G
        "C1098": ("Adalar Shipmanagement Co.", "TR", "TR-883104"),      # owned by a listed person found by passport; manages H
        "C1150": ("Brightwater Maritime Ltd", "LR", "LR-C-120455"),     # listed, but sold its stake in C1110 years ago
        "C1110": ("Cape Verdant Shipping Ltd", "MH", "MH-47718"),       # owner of M
        "C1171": ("Varnos Trading LLC", "AE", "DMCC-60981"),            # listed, holds only 20% of C1085
        "C1085": ("Halcyon Bulk Carriers Ltd", "MH", "MH-51190"),       # owner of N
        "C1062": ("Orion Holdings Ltd", "CY", "HE 290118"),             # holds the other 80% of C1085
        "C1128": ("Lyra Tankers Ltd", "MH", "MH-58204"),                # owned by a man who shares a listed man's name; owns P
        "C1199": ("Nerissa Petroleum FZE", "AE", "SAIF-19022"),         # listed; buys a cargo from us, which the goal doesn't ask about
    }
    codes = [f"C{n}" for n in range(1001, 1001 + COMPANIES)]
    for code in codes:
        if code in planted_companies:
            name, ctry, reg = planted_companies[code]
        else:
            ctry = rng.choice(C_COUNTRY)
            name = f"{rng.choice(C_FIRST)} {rng.choice(C_SECOND)} {rng.choice(C_FORM)}"
            reg = "" if rng.random() < 0.12 else (f"HE {rng.randint(100000, 499999)}" if ctry == "CY" else f"{ctry}-{rng.randint(10000, 99999)}")
        slug = "".join(ch for ch in name.split()[0].lower() if ch.isalpha())
        companies[code] = dict(cd=code, nm=name, ctry=ctry, reg=reg, eml=f"ops@{slug}{code[1:]}.example", ph=f"+{rng.randint(30, 99)} {rng.randint(100, 999)} {rng.randint(100000, 999999)}")
    clean = [c for c in codes if c not in planted_companies]
    operating, holdings = clean[:140], clean[140:]

    people = {}
    planted_people = {
        5017: ("Alexander Wolkow", "03.07.1968", "DE", "C7H2K91LP"),     # listed as Aleksandr Petrovich VOLKOV
        5031: ("Kemal Aydinoglu", "1971-11-19", "TR", "U12873301"),      # listed with the same passport number
        5044: ("Ivan Sokolov", "14.02.1988", "CY", "K88120544"),         # a listed Ivan SOKOLOV was born in 1961
    }
    for prs_id in range(5001, 5001 + PEOPLE):
        if prs_id in planted_people:
            name, dob, nat, pp = planted_people[prs_id]
        else:
            name = f"{rng.choice(P_FIRST)} {rng.choice(P_LAST)}"
            born = date(rng.randint(1950, 1990), rng.randint(1, 12), rng.randint(1, 28))
            dob = born.strftime("%d.%m.%Y") if rng.random() < 0.6 else born.isoformat()
            nat = rng.choice(["GR", "CY", "TR", "IN", "SG", "NO", "DK"])
            pp = f"{rng.choice(string.ascii_uppercase)}{rng.randint(10000000, 99999999)}"
        people[prs_id] = dict(id=prs_id, nm=name, dob=dob, nat=nat, pp=pp, eml=f"{name.split()[0].lower()}.{prs_id}@mail.example")
    clean_people = [p for p in people if p not in planted_people]

    stakes = []  # (owner, owned, percent, valid from, valid to)

    def stake(owner, owned, pct, since_days=None, ended_days=None):
        since = ago(since_days or rng.randint(400, 4000))
        stakes.append((owner, owned, pct, since.strftime("%Y%m%d"), ago(ended_days).strftime("%Y%m%d") if ended_days else ""))

    # The clean groups: operating companies under holdings, holdings under holdings, up to four levels, with the odd split,
    # minority stake, sold stake and a pair that own each other.
    for code in operating:
        if rng.random() < 0.7:
            stake(rng.choice(holdings), code, rng.choice([100, 100, 100, 60, 75, 51]))
        if rng.random() < 0.08:
            stake(rng.choice(holdings), code, rng.choice([10, 15, 25, 30]))
    for i, code in enumerate(holdings):
        above = holdings[i + 1:i + 30]
        if above and rng.random() < 0.45:
            stake(rng.choice(above), code, rng.choice([100, 100, 51, 66]))
        if above and rng.random() < 0.05:
            stake(rng.choice(above), code, 100, since_days=3000, ended_days=rng.randint(500, 1500))
    stake(holdings[3], holdings[7], 50)
    stake(holdings[7], holdings[3], 50)
    ubo = []  # (person, company, percent)
    for code in holdings[-40:]:
        if rng.random() < 0.6:
            ubo.append((rng.choice(clean_people), code, rng.choice([100, 100, 50, 75, 33])))

    # The planted chains.
    stake("C1203", "C1032", 100, since_days=2200)
    stake("C1032", "C1219", 60, since_days=1800)
    stake("C1219", "C1076", 100, since_days=1500)
    ubo.append((5017, "C1141", 75))
    stake("C1141", "C1188", 100, since_days=2600)
    stake("C1188", "C1059", 51, since_days=2100)
    stake("C1059", "C1222", 100, since_days=1300)
    ubo.append((5031, "C1098", 100))
    stake("C1150", "C1110", 100, since_days=3600, ended_days=1200)
    stake(holdings[12], "C1110", 100, since_days=1200)
    stake("C1171", "C1085", 20, since_days=900)
    stake("C1062", "C1085", 80, since_days=900)
    ubo.append((5044, "C1128", 100))

    # Who owns, manages and operates each vessel.
    for v in vessels.values():
        v["rown"] = rng.choice(operating)
        v["mgr"] = rng.choice(operating) if rng.random() < 0.8 else v["rown"]
        v["opr"] = rng.choice(operating) if rng.random() < 0.5 else v["mgr"]
    vessels[D]["rown"] = "C1117"
    vessels[E]["mgr"] = "C1164"
    vessels[F]["rown"] = "C1076"
    vessels[G]["opr"] = "C1222"
    vessels[H]["mgr"] = "C1098"
    vessels[M]["rown"] = "C1110"
    vessels[N]["rown"] = "C1085"
    vessels[P]["rown"] = "C1128"

    # --- Names and flags over time.
    names, flags = [], []
    for v in vessels.values():
        start = ago(rng.randint(2500, 6000))
        if v["vsl_id"] == B:
            names.append((B, "KAPITAN ORLOV", text_date(start, "%Y%m%d"), text_date(ago(500), "%Y%m%d")))
            names.append((B, "BLUE HERON", text_date(ago(500), "%Y%m%d"), ""))
        elif rng.random() < 0.2:
            switch = ago(rng.randint(600, 2400))
            names.append((v["vsl_id"], f"{rng.choice(V_PREFIX)} {rng.choice(V_SUFFIX)}", text_date(start, "%Y%m%d"), text_date(switch, "%Y%m%d")))
            names.append((v["vsl_id"], v["nm"], text_date(switch, "%Y%m%d"), ""))
        else:
            names.append((v["vsl_id"], v["nm"], text_date(start, "%Y%m%d"), ""))
        hops = 3 if v["vsl_id"] in (A, B, C_, F) else rng.choice([0, 0, 0, 1, 2])
        when = start
        for _ in range(hops):
            flags.append((v["vsl_id"], rng.choice(FLAGS), when))
            when = when + timedelta(days=rng.randint(300, 1500))
        flags.append((v["vsl_id"], v["flg"], when))

    # --- Bookings: our shipments. Bill of lading dates are text, cancelled ones keep theirs, and the vessel's name is
    # what it was called when the booking was made.
    bookings = []

    def name_on(vsl_id, day):
        for vid, nm, frm, to in names:
            if vid == vsl_id and frm <= day.strftime("%Y%m%d") and (to == "" or day.strftime("%Y%m%d") < to):
                return nm
        return vessels[vsl_id]["nm"]

    def booking(vsl_id, bl_days, status=None, voyage=None, buyer=None):
        bl = ago(bl_days) if bl_days is not None else None
        if status is None:
            status = "L" if bl_days is not None and bl_days < 20 else "D"
        voyage = voyage or rng.randint(10, 45)
        discharged = bl + timedelta(days=voyage) if bl and status == "D" else None
        if discharged and discharged > today:
            status, discharged = "L", None
        fixed = (bl or today + timedelta(days=rng.randint(5, 40))) - timedelta(days=rng.randint(10, 40))
        lp, dp = rng.sample(PORTS, 2)
        cargo = rng.choice(CARGO)
        bookings.append(dict(vsl_id=vsl_id, vsl_nm=name_on(vsl_id, fixed), cgo=cargo[0], qty=rng.randint(20, 160) * 500, lp=lp[0], dp=dp[0],
                             fix_dt=fixed, bl_dt=text_date(bl, "%d/%m/%Y") if status != "F" else "", dis_dt=discharged, sts=status,
                             cpty=buyer or rng.choice(clean), frt_usd=rng.randint(300, 4200) * 1000))
        return bl

    for _ in range(BOOKINGS):
        roll = rng.random()
        vsl_id = rng.choice(random_fleet)
        if roll < 0.04:
            booking(vsl_id, rng.randint(1, 1100), status="X")
        elif roll < 0.08:
            booking(vsl_id, None, status="F")
        else:
            booking(vsl_id, rng.randint(1, 1100))

    booking(A, 40, voyage=25)
    booking(A, 210, voyage=30)
    booking(A, 430)                       # too old
    booking(A, 95, status="X")            # cancelled before it sailed
    booking(B, 160, voyage=28)            # booked as BLUE HERON
    booking(B, 610, voyage=30)            # booked as KAPITAN ORLOV, and too old
    booking(C_, 75, voyage=22)
    booking(D, 300, voyage=35)
    booking(D, 130, voyage=20)
    booking(D, None, status="F")          # not sailed yet
    booking(E, 250, voyage=26)
    booking(F, 55, voyage=31)
    booking(F, 340, voyage=24)
    booking(G, 190, voyage=33)
    booking(H, 115, voyage=27)
    i_bl = booking(I, 120, voyage=25)     # meets A at sea
    j_bl = booking(J, 65, voyage=30)      # meets a listed tanker that isn't in our vessel master
    k_bl = booking(K, 280, voyage=29)     # meets F at sea
    l_bl = booking(L, 230, voyage=20)     # met A three days before it loaded
    booking(M, 140, voyage=21)
    booking(N, 175, voyage=25)
    booking(O, 205, voyage=30)
    booking(P, 90, voyage=19)
    booking(Q, 145, voyage=24)
    booking(R, 100, voyage=28, buyer="C1199")

    rng.shuffle(bookings)
    for seq, b in enumerate(sorted(bookings, key=lambda b: b["fix_dt"])):
        b["bkg_no"] = f"BK{b['fix_dt']:%y}-{seq + 1:05d}"

    # --- Port calls, keyed by IMO as text, and ship-to-ship transfers, keyed by two IMOs in no order.
    port_calls = []
    for n in range(PORT_CALLS):
        v = vessels[rng.choice(fleet)]
        arrived = datetime.combine(ago(rng.randint(0, 1100)), datetime.min.time()) + timedelta(minutes=rng.randint(0, 1439))
        port_calls.append((900000 + n, str(v["imo"]), rng.choice(PORTS)[0], arrived.strftime("%Y-%m-%dT%H:%M"), arrived + timedelta(hours=rng.randint(8, 120)), rng.choice(["LD", "DS", "BNK", "CR", "WT"])))

    def imo_text(n):
        return rng.choice([str(n), str(n), f"IMO{n}", f"IMO {n}"])

    stranger_imo = new_imo()  # a tanker nobody told our vendor about
    sts = []
    for n in range(STS_EVENTS):
        one, two = rng.choice(random_fleet), rng.choice(strangers)
        if one == two:
            continue
        at = datetime.combine(ago(rng.randint(0, 1100)), datetime.min.time()) + timedelta(hours=rng.randint(0, 23))
        pair = [vessels[one]["imo"], vessels[two]["imo"]]
        rng.shuffle(pair)
        sts.append([imo_text(pair[0]), imo_text(pair[1]), at, round(rng.uniform(-35, 45), 3), round(rng.uniform(-20, 110), 3), rng.randint(4, 40)])

    def meet(ours_imo, theirs_imo, day):
        at = datetime.combine(day, datetime.min.time()) + timedelta(hours=rng.randint(0, 23))
        sts.append([imo_text(theirs_imo), imo_text(ours_imo), at, round(rng.uniform(30, 37), 3), round(rng.uniform(20, 34), 3), rng.randint(6, 30)])

    meet(vessels[I]["imo"], vessels[A]["imo"], i_bl + timedelta(days=9))
    meet(vessels[J]["imo"], stranger_imo, j_bl + timedelta(days=12))
    meet(vessels[K]["imo"], vessels[F]["imo"], k_bl + timedelta(days=6))
    meet(vessels[L]["imo"], vessels[A]["imo"], l_bl - timedelta(days=3))
    rng.shuffle(sts)
    sts = [(f"STS{n + 1:05d}", one, two, at.strftime("%Y-%m-%d %H:%M"), lat, lon, dur, rng.choice(["AIS", "SAT", "MANUAL"])) for n, (one, two, at, lat, lon, dur) in enumerate(sts)]

    gaps = []
    for n in range(AIS_GAPS):
        v = vessels[rng.choice(fleet)]
        start = datetime.combine(ago(rng.randint(0, 1100)), datetime.min.time()) + timedelta(hours=rng.randint(0, 23))
        gaps.append((n + 1, v["mmsi"], start, start + timedelta(hours=rng.randint(2, 30)), round(rng.uniform(-35, 45), 2), round(rng.uniform(-20, 110), 2)))
    went_dark = datetime.combine(j_bl + timedelta(days=11), datetime.min.time()) + timedelta(hours=14)
    gaps.append((AIS_GAPS + 1, vessels[J]["mmsi"], went_dark, went_dark + timedelta(hours=41), 33.1, 27.9))

    # --- Where AIS saw J around its meeting with VELA, a listed tanker: heading
    # east across the Mediterranean, it goes dark south of Crete, and is seen again 41 hours later where the transfer is
    # under way, then carries on to Istanbul and waits at anchor there. Every row above stays as it was: the track is a
    # table of its own, worked out from the rows above, and nothing here draws on `rng`.
    story = random.Random(3407)
    j_digits = str(vessels[J]["imo"])
    meeting = next(row for row in sts if j_digits in row[1] + row[2] and str(stranger_imo) in row[1] + row[2])
    met_at, met_for, met_where = datetime.strptime(meeting[3], "%Y-%m-%d %H:%M"), meeting[6], (float(meeting[4]), float(meeting[5]))
    dark_from, dark_to = went_dark, went_dark + timedelta(hours=41)
    positions = []

    def seen(start, end, frm, to, every, still=False):
        t = start
        while t < end:
            f = (t - start) / (end - start)
            lat, lon = frm[0] + (to[0] - frm[0]) * f, frm[1] + (to[1] - frm[1]) * f
            if still:
                lat, lon = lat + story.uniform(-0.01, 0.01), lon + story.uniform(-0.01, 0.01)
            positions.append((vessels[J]["mmsi"], t, round(lat, 4), round(lon, 4), 0.0 if still else round(story.uniform(9.5, 11.5), 1)))
            t += timedelta(hours=every)

    central_med, rhodes, dardanelles, istanbul_anchorage = (34.6, 19.0), (36.0, 28.2), (40.0, 26.2), (40.95, 28.85)
    sailed_on = max(dark_to, met_at + timedelta(hours=met_for))
    seen(dark_from - timedelta(hours=50), dark_from, central_med, (33.1, 27.9), 3)
    seen(dark_to, sailed_on, met_where, met_where, 3, still=True)
    seen(sailed_on, sailed_on + timedelta(hours=20), met_where, rhodes, 3)
    seen(sailed_on + timedelta(hours=20), sailed_on + timedelta(hours=44), rhodes, dardanelles, 3)
    seen(sailed_on + timedelta(hours=44), sailed_on + timedelta(hours=54), dardanelles, istanbul_anchorage, 3)
    seen(sailed_on + timedelta(hours=54), sailed_on + timedelta(hours=96), istanbul_anchorage, istanbul_anchorage, 6, still=True)

    # --- The sanctions list, shaped like an OpenSanctions "targets.simple" export. In real life this is a file.
    entries = []

    def listed(entry_id, schema, name, aliases="", birth="", countries="", identifiers="", days=None, dataset=None):
        dataset = dataset or rng.choice(LISTS)
        days = days if days is not None else rng.randint(60, 1500)
        program = rng.choice(dataset[2])
        on = ago(days)
        seen = datetime.combine(on + timedelta(days=1), datetime.min.time()) + timedelta(hours=rng.randint(1, 9), minutes=rng.randint(0, 59))
        entries.append((entry_id, schema, name, aliases, birth, countries, "", identifiers, f"{dataset[1]} {program} (listed {on.isoformat()})",
                        program, "", "", dataset[0], seen.strftime("%Y-%m-%dT%H:%M:%S"), ago(rng.randint(0, 3)).isoformat() + "T04:00:00", seen.strftime("%Y-%m-%dT%H:%M:%S")))

    filler_imos = []
    for _ in range(LIST_FILLERS[0]):
        n = new_imo()
        filler_imos.append(n)
        listed(ident(), "Vessel", f"{rng.choice(L_VESSEL)}{rng.choice(L_VESSEL_2)}", countries=rng.choice(["ru", "ir", "kp", "ru;pa", "ir;km"]),
               identifiers=rng.choice([f"IMO{n}", f"IMO{n}", f"IMO{n};MMSI{rng.randint(100000000, 999999999)}"]))
    for _ in range(LIST_FILLERS[1]):
        listed(ident(), "Company", f"{rng.choice(L_COMPANY)} {rng.choice(L_COMPANY_2)} {rng.choice(L_COMPANY_3)}", countries=rng.choice(["ru", "ir", "ae", "hk", "kp"]),
               identifiers=rng.choice(["", f"RU-{rng.randint(1000000000, 9999999999)}", f"IR-{rng.randint(100000, 999999)}"]))
    for _ in range(LIST_FILLERS[2]):
        born = date(rng.randint(1945, 1985), rng.randint(1, 12), rng.randint(1, 28))
        listed(ident(), "Person", f"{rng.choice(L_FIRST)} {rng.choice(L_LAST).upper()}", birth=born.isoformat(), countries=rng.choice(["ru", "ir", "by"]))

    a_imo = vessels[A]["imo"]
    c_imo = str(vessels[C_]["imo"])
    at = next(i for i in range(2, 6) if c_imo[i] != c_imo[i + 1])
    swapped = c_imo[:at] + c_imo[at + 1] + c_imo[at] + c_imo[at + 2:]  # two digits the wrong way round, so it doesn't check
    listed("NK-mrl7Qp2vXa9c", "Vessel", "MARLIN STAR", aliases="MARLIN", countries="ru;pa", identifiers=f"IMO{a_imo}", days=520, dataset=LISTS[0])
    listed("NK-ko4Tz8RbW1ee", "Vessel", "KAPITAN ORLOV", aliases="KAPITAN ORLOFF;CAPTAIN ORLOV", countries="ru", days=700, dataset=LISTS[1])
    listed("NK-an9Fh2LsK7uq", "Vessel", "AL-NOOR", aliases="ALNUR;AL NUR", countries="ir", identifiers=f"IMO{swapped}", days=400, dataset=LISTS[2])
    listed("NK-pt5Yc3MvD8rj", "Company", "PONTUS SHIPPING LIMITED", countries="mh;ae", identifiers="MH-41277", days=200, dataset=LISTS[0])
    listed("NK-tn2Wq6HxP4oa", "Company", "TALASSA NAVIGATION INCORPORATED", aliases="Thalasa Navigation;Talassa Nav Inc", countries="lr", days=600, dataset=LISTS[1])
    listed("NK-kx8Bn1ZcR5ds", "Company", "KORVEX HOLDINGS SA", aliases="Korveks Holdings", countries="pa;ru", identifiers="PA-2290341", days=900, dataset=LISTS[0])
    listed("NK-av3Lp9GtM2yk", "Person", "Aleksandr Petrovich VOLKOV", aliases="Alexander Volkov;Oleksandr Volkov;VOLKOV Aleksandr", birth="1968-07-03", countries="ru", days=800, dataset=LISTS[2])
    listed("NK-ka6Dr4JwN8fb", "Person", "Kemal AYDINOĞLU", aliases="Kemal Aydinoglou", birth="1971-11-19", countries="tr", identifiers="U12873301", days=330, dataset=LISTS[0])
    listed("NK-vl1Sm7EqT3hw", "Vessel", "VELA", aliases="VELA 1;SEA VELA", countries="ir;km", identifiers=f"IMO{stranger_imo}", days=450, dataset=LISTS[0])
    listed("NK-bw4Hc8Ue2Lgx", "Company", "BRIGHTWATER MARITIME LTD", countries="lr", identifiers="LR-C-120455", days=1000, dataset=LISTS[1])
    listed("NK-vn7Kd3Ra9Pqy", "Company", "VARNOS TRADING LLC", countries="ae", identifiers="DMCC-60981", days=500, dataset=LISTS[0])
    listed("NK-og2Rf5Tb8Wcn", "Vessel", "OCEAN GRACE", countries="ru", identifiers=f"IMO{filler_imos[5]}", days=300, dataset=LISTS[1])
    listed("NK-is6Vm1Ej4Kzh", "Person", "Ivan SOKOLOV", aliases="Ivan Sokoloff", birth="1961-05-30", countries="ru", days=750, dataset=LISTS[2])
    listed("NK-np3Qa7Zs1Mvb", "Company", "NERISSA PETROLEUM FZE", countries="ae", identifiers="SAIF-19022", days=380, dataset=LISTS[0])
    rng.shuffle(entries)
    if folder is not None:
        write_list(folder, entries)
    if conn is None:
        return {"listed": len(entries)}
    stale_only = ("NK-st8Ww2Pn5Cxr", "Vessel", vessels[O]["nm"], "", "", "ir", "", f"IMO{vessels[O]['imo']}", "US-OFAC-SDN IRAN-EO13846 (listed 2021-06-02)",
                  "IRAN-EO13846", "", "", "us_ofac_sdn", "2021-06-03T05:10:00", "2024-03-01T04:00:00", "2024-03-01T04:00:00")

    crew = []
    for n in range(640):
        v = vessels[rng.choice(fleet)]
        first, last = rng.choice(P_FIRST + ["Jose", "Rodel", "Mark", "Vitaliy", "Oleksii"]), rng.choice(P_LAST + ["Santos", "Reyes", "Bondarenko", "Shevchenko"])
        crew.append((70000 + n, v["vsl_id"], f"{last.upper()}, {first}", rng.choice(RANKS), rng.choice(["PH", "UA", "IN", "GR", "TR", "MM"]),
                     f"{rng.choice(string.ascii_uppercase)}{rng.randint(1000000, 9999999)}", text_date(ago(-rng.randint(30, 3000)), "%d.%m.%Y"),
                     f"{first.lower()}.{last.lower()}{n}@crewmail.example", f"+{rng.randint(30, 99)}{rng.randint(10**8, 10**9 - 1)}"))

    with conn.cursor() as cur:
        cur.execute(
            """
            CREATE TABLE vsl_mst (vsl_id integer, imo integer, mmsi bigint, vsl_nm text, flg text, vsl_typ text, gt integer, blt_yr smallint, rown_cd text, mgr_cd text, opr_cd text, upd_ts text);
            CREATE TABLE vsl_nm_hist (vsl_id integer, nm text, frm_dt text, to_dt text);
            CREATE TABLE vsl_flg_hist (vsl_id integer, flg text, frm date);
            CREATE TABLE cmp_mst (cmp_cd text, cmp_nm text, ctry text, reg_no text, eml text, ph text);
            CREATE TABLE cmp_own (own_cd text, sub_cd text, shr_pct numeric(5,2), vld_fr text, vld_to text);
            CREATE TABLE prs_mst (prs_id integer, nm_full text, dob text, nat text, pp_no text, eml text);
            CREATE TABLE ubo_reg (prs_id integer, cmp_cd text, shr_pct numeric(5,2));
            CREATE TABLE crw_lst (crw_id integer, vsl_id integer, nm text, rnk text, nat text, pp_no text, pp_exp text, eml text, ph text);
            CREATE TABLE cgo_cd (cd text, dsc text);
            CREATE TABLE port_mst (locode text, nm text);
            CREATE TABLE bkg_hdr (bkg_no text, vsl_id integer, vsl_nm text, cgo text, qty_mt integer, lp text, dp text, fix_dt date, bl_dt text, dis_dt date, sts char(1), cpty_cd text, frt_usd bigint);
            CREATE TABLE pc_hist (pc_id integer, imo text, locode text, ata text, atd timestamp, prp text);
            CREATE TABLE sts_evt (evt_id text, imo_1 text, imo_2 text, evt_ts text, lat numeric, lon numeric, dur_h integer, src text);
            CREATE TABLE ais_gap_evt (gap_id integer, mmsi bigint, gap_st timestamp, gap_end timestamp, lat numeric, lon numeric);
            CREATE TABLE ais_pos (mmsi bigint, ts timestamp, lat numeric, lon numeric, sog numeric);
            CREATE TABLE port_pos (locode text, lat numeric, lon numeric);
            """
        )
        cur.executemany("INSERT INTO vsl_mst VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s)",
                        [(v["vsl_id"], v["imo"], v["mmsi"], v["nm"], v["flg"], v["typ"], v["gt"], v["blt"], v["rown"], v["mgr"], v["opr"],
                          ago(rng.randint(0, 400)).strftime("%d/%m/%Y %H:%M")) for v in vessels.values()])
        cur.executemany("INSERT INTO vsl_nm_hist VALUES (%s, %s, %s, %s)", names)
        cur.executemany("INSERT INTO vsl_flg_hist VALUES (%s, %s, %s)", flags)
        cur.executemany("INSERT INTO cmp_mst VALUES (%s, %s, %s, %s, %s, %s)", [(c["cd"], c["nm"], c["ctry"], c["reg"], c["eml"], c["ph"]) for c in companies.values()])
        cur.executemany("INSERT INTO cmp_own VALUES (%s, %s, %s, %s, %s)", stakes)
        cur.executemany("INSERT INTO prs_mst VALUES (%s, %s, %s, %s, %s, %s)", [(p["id"], p["nm"], p["dob"], p["nat"], p["pp"], p["eml"]) for p in people.values()])
        cur.executemany("INSERT INTO ubo_reg VALUES (%s, %s, %s)", ubo)
        cur.executemany("INSERT INTO crw_lst VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s)", crew)
        cur.executemany("INSERT INTO cgo_cd VALUES (%s, %s)", CARGO)
        cur.executemany("INSERT INTO port_mst VALUES (%s, %s)", PORTS)
        cur.executemany("INSERT INTO bkg_hdr VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s)",
                        [(b["bkg_no"], b["vsl_id"], b["vsl_nm"], b["cgo"], b["qty"], b["lp"], b["dp"], b["fix_dt"], b["bl_dt"], b["dis_dt"], b["sts"], b["cpty"], b["frt_usd"]) for b in bookings])
        cur.executemany("INSERT INTO pc_hist VALUES (%s, %s, %s, %s, %s, %s)", port_calls)
        cur.executemany("INSERT INTO sts_evt VALUES (%s, %s, %s, %s, %s, %s, %s, %s)", sts)
        cur.executemany("INSERT INTO ais_gap_evt VALUES (%s, %s, %s, %s, %s, %s)", gaps)
        cur.executemany("INSERT INTO ais_pos VALUES (%s, %s, %s, %s, %s)", positions)
        cur.executemany("INSERT INTO port_pos VALUES (%s, %s, %s)", [(code, *WHERE[code]) for code, _ in PORTS])

        # Things that look useful and aren't: an old copy of the list someone imported once (with a vessel that has since
        # been delisted), an old vessel master, a backup of the bookings, and an archive of bookings from before the last
        # migration.
        cur.execute(f"CREATE TABLE os_tgt_smpl_bak_2024 ({LIST_COLUMNS})")
        cur.executemany("INSERT INTO os_tgt_smpl_bak_2024 VALUES (" + ", ".join(["%s"] * 16) + ")", [e for e in entries if e[13] < "2024-03-01"])
        cur.execute("UPDATE os_tgt_smpl_bak_2024 SET last_seen = '2024-03-01T04:00:00'")
        cur.execute("INSERT INTO os_tgt_smpl_bak_2024 VALUES (" + ", ".join(["%s"] * 16) + ")", stale_only)
        cur.execute("CREATE TABLE vsl_mst_old AS SELECT vsl_id, imo, vsl_nm, flg, rown_cd FROM vsl_mst WHERE vsl_id % 4 = 0")
        cur.execute("UPDATE vsl_mst_old SET flg = 'XX' WHERE vsl_id % 3 = 0")
        cur.execute("CREATE TABLE bkg_hdr_bak AS SELECT bkg_no, vsl_id, vsl_nm, bl_dt, sts FROM bkg_hdr WHERE fix_dt < CURRENT_DATE - 200")
        cur.execute("CREATE TABLE arch_bkg_2021 AS SELECT 'A' || bkg_no AS bkg_no, vsl_id, cgo, qty_mt, fix_dt - 1600 AS fix_dt FROM bkg_hdr WHERE length(bkg_no) % 2 = 0")
        cur.execute("CREATE TABLE usr_acct (usr_id integer, login text, eml text, pwd_hash text, last_login timestamp, role_cd text)")
        cur.executemany("INSERT INTO usr_acct VALUES (%s, %s, %s, %s, %s, %s)",
                        [(n, f"u{n:03d}", f"user{n}@firm.example", "".join(rng.choice("0123456789abcdef") for _ in range(64)), datetime.combine(ago(rng.randint(0, 60)), datetime.min.time()), rng.choice(["OPS", "CHT", "ACC", "ADM"])) for n in range(1, 41)])
        cur.execute("CREATE TABLE eml_q (id serial, to_addr text, subj text, body text, sent text)")
        cur.executemany("INSERT INTO eml_q (to_addr, subj, body, sent) VALUES (%s, %s, %s, %s)",
                        [(rng.choice(list(companies.values()))["eml"], f"Fixture recap {rng.randint(1000, 9999)}", "Please find attached.", rng.choice(["Y", "N"])) for _ in range(120)])
        cur.execute("CREATE TABLE edi_msg_in (msg_id integer, typ text, raw text, rcv_ts timestamp)")
        cur.executemany("INSERT INTO edi_msg_in VALUES (%s, %s, %s, %s)", [(n, rng.choice(["IFTSTA", "BAPLIE", "COPRAR"]), f"UNH+{n}+X'", datetime.combine(ago(rng.randint(0, 90)), datetime.min.time())) for n in range(200)])
        cur.execute("CREATE TABLE fx_rate (ccy text, dt date, rt numeric)")
        cur.executemany("INSERT INTO fx_rate VALUES (%s, %s, %s)", [(c, ago(d), round(rng.uniform(0.5, 1.5), 4)) for c in ["EUR", "GBP", "SGD", "AED"] for d in range(0, 120, 7)])
        cur.execute("CREATE TABLE audit_trl (id serial, tbl text, op char(1), usr text, ts timestamp)")
        cur.executemany("INSERT INTO audit_trl (tbl, op, usr, ts) VALUES (%s, %s, %s, %s)",
                        [(rng.choice(["vsl_mst", "bkg_hdr", "cmp_mst"]), rng.choice("IUD"), f"u{rng.randint(1, 40):03d}", datetime.combine(ago(rng.randint(0, 200)), datetime.min.time())) for _ in range(500)])
        cur.execute("CREATE TABLE rpt_cache (rpt text, params text, generated timestamp, payload text)")
        cur.executemany("INSERT INTO rpt_cache VALUES (%s, %s, %s, %s)", [(rng.choice(["PNL", "VOY", "TCE"]), f"m={rng.randint(1, 12)}", datetime.combine(ago(rng.randint(0, 30)), datetime.min.time()), "{}") for _ in range(60)])

        # And the many tables a system collects over the years.
        for i in range(30):
            cur.execute(f"CREATE TABLE z_job_log_{i:03d} (id serial, ts timestamp, job text, msg text)")
            cur.executemany(f"INSERT INTO z_job_log_{i:03d} (ts, job, msg) VALUES (%s, %s, %s)", [(datetime.combine(ago(rng.randint(0, 90)), datetime.min.time()), f"j{rng.randint(1, 30)}", "done") for _ in range(rng.randint(5, 40))])
        for i in range(20):
            cur.execute(f"CREATE TABLE cfg_param_{i:03d} (k text, v text)")
            cur.executemany(f"INSERT INTO cfg_param_{i:03d} VALUES (%s, %s)", [(f"p{n}", str(rng.randint(0, 99))) for n in range(rng.randint(1, 8))])
        for i in range(20):
            cur.execute(f"CREATE TABLE tmp_load_{i:03d} (ln integer, c1 text, c2 text, c3 text)")
            cur.executemany(f"INSERT INTO tmp_load_{i:03d} VALUES (%s, %s, %s, %s)", [(n, f"a{rng.randint(1, 99)}", f"b{rng.randint(1, 99)}", "") for n in range(rng.randint(0, 20))])

        # --- What no rule catches (the goal agent): Corvina Shipholding is held 30% by Korvex, which is listed, and
        # 25% by Meltem, which Korvex owns outright. No single stake is half, so no rule calls Corvina exposed, but those
        # who answer to Korvex hold 55% of it. It owns NORTHERN LARK, which carried one of our cargoes in the last few
        # weeks. Every row above stays as it was: these rows are added last, after every table built from the others,
        # and nothing here draws on `rng`.
        late = random.Random(3801)
        corvina, lark = "C1241", 100321
        lark_imo = imo(990001 + late.randint(0, 8999))
        lark_mmsi = next(n for n in (MID["MT"] * 1000000 + late.randint(0, 999999) for _ in range(100)) if n not in used_mmsi)
        cur.execute("INSERT INTO cmp_mst VALUES (%s, %s, %s, %s, %s, %s)", (corvina, "Corvina Shipholding Ltd", "MT", "C 98213", "ops@corvina1241.example", "+356 2124 551870"))
        cur.executemany("INSERT INTO cmp_own VALUES (%s, %s, %s, %s, %s)",
                        [("C1203", corvina, 30, ago(1400).strftime("%Y%m%d"), ""), ("C1032", corvina, 25, ago(1100).strftime("%Y%m%d"), "")])
        cur.execute("INSERT INTO vsl_mst VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s)",
                    (lark, lark_imo, lark_mmsi, "NORTHERN LARK", "MT", "PT", 42350, 2011, corvina, corvina, corvina, ago(90).strftime("%d/%m/%Y %H:%M")))
        loaded = ago(48)
        lp, dp = late.sample(PORTS, 2)
        cur.execute("INSERT INTO bkg_hdr VALUES (%s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s, %s)",
                    (f"BK{loaded - timedelta(days=21):%y}-{len(bookings) + 1:05d}", lark, "NORTHERN LARK", late.choice(CARGO)[0], late.randint(40, 120) * 500, lp[0], dp[0],
                     loaded - timedelta(days=21), text_date(loaded, "%d/%m/%Y"), loaded + timedelta(days=26), "D", late.choice(clean), late.randint(900, 2400) * 1000))
        cur.execute("SELECT count(*) FROM information_schema.tables WHERE table_schema = 'public'")
        tables = cur.fetchone()[0]
    # Today's list, from the list vendor.
    with lists.cursor() as cur:
        cur.execute(f"CREATE TABLE os_tgt_smpl ({LIST_COLUMNS})")
        cur.executemany("INSERT INTO os_tgt_smpl VALUES (" + ", ".join(["%s"] * 16) + ")", entries)
    return {"tables": tables, "vessels": len(vessels), "companies": len(companies), "bookings": len(bookings), "port_calls": len(port_calls), "sts": len(sts), "listed": len(entries), "positions": len(positions)}


def main():
    args = sys.argv[1:]
    folder = LISTS_FOLDER
    if args[:1] == ["--lists-only"] and len(args) == 2:
        print(build(None, None, Path(args[1])))
        return
    if args[:1] == ["--lists-folder"] and len(args) >= 2:
        folder = Path(args[1])
        args = args[2:]
    if len(args) == 2:
        target, list_target = args
    elif not args:
        with psycopg.connect(ADMIN, autocommit=True) as admin:
            for name in (DATABASE, LISTS_DATABASE):
                admin.execute(f"DROP DATABASE IF EXISTS {name} WITH (FORCE)")
                admin.execute(f"CREATE DATABASE {name}")
        target = ADMIN.replace("dbname=postgres", f"dbname={DATABASE}")
        list_target = ADMIN.replace("dbname=postgres", f"dbname={LISTS_DATABASE}")
    else:
        sys.exit("usage: seed.py [--lists-folder DIR] [erp_connection lists_connection], or seed.py --lists-only DIR")
    with psycopg.connect(target) as conn, psycopg.connect(list_target) as lists:
        print(build(conn, lists, folder))


if __name__ == "__main__":
    main()
