"""Makes an order system the way old ones are, to try onboarding on: hundreds of tables with no declared keys, German
abbreviations for names, numbers kept as text with zeros in front, dates as text in two formats, a status only this
year's orders have, last year's copies of the main tables, and logs, imports and empty tables around the few that matter.
Every row is made up, and the same ones every time.

    py -3 scripts/messy_erp.py "host=127.0.0.1 port=55441 user=erp password=erp-dev dbname=postgres" --tables 600

It makes the database `messy_erp` beside the one it signs in to, over any it made before, and prints what's true of it:
the links between the main tables, and the code that only new rows have. `--drop` takes it away again."""

import argparse
import json

import psycopg
from psycopg.conninfo import make_conninfo

NAME = "messy_erp"

# What's really there, by table: how many rows, and how each is made from its number `g`.
MAIN = {
    # Customer numbers are text with zeros in front here, and plain numbers on the orders.
    "kd_st": (120_000, """lpad((100000 + g)::text, 10, '0') AS kdnr, 'Kunde ' || (g * 7919 % 120000) AS nm1, CASE WHEN g % 9 = 0 THEN 'GmbH' END AS nm2,
        (ARRAY['DE','AT','CH','PL'])[1 + g % 4] AS lkz, 'M' || (g % 40) AS vtnr, CASE WHEN g % 50 = 0 THEN 'X' ELSE '' END AS lsp, '0' AS mandt"""),
    "auf_k": (400_000, """(4000000 + g)::bigint AS aufnr, (100000 + 1 + (g * 6151) % 120000)::numeric(10, 0) AS kdnr, to_char(date '2015-01-01' + (g / 110)::int, 'YYYYMMDD') AS audat,
        CASE WHEN g > 392000 AND g % 3 = 0 THEN '70' ELSE (ARRAY['10','20','30','30','30'])[1 + g % 5] END AS sts, (g % 5000) / 7.0 AS nwert, 'EUR' AS wae, '0' AS mandt"""),
    "auf_p": (1_200_000, """(4000001 + (g - 1) / 3)::bigint AS aufnr, 10 * (1 + (g - 1) % 3) AS posnr, 'A-' || lpad((1 + (g * 7) % 60000)::text, 6, '0') AS artnr, 1 + g % 30 AS mng, round((g % 900) / 3.0, 2) AS vkp"""),
    "art_st": (60_000, """'A-' || lpad(g::text, 6, '0') AS artnr, 'Artikel ' || g AS bez, (1 + g % 2500)::int AS lfnr, (ARRAY['ST','KG','M'])[1 + g % 3] AS me, round((g % 700) / 4.0, 2) AS ekp"""),
    "lief_st": (2_500, "g::int AS lfnr, 'Lieferant ' || g AS nm1, 'Ort ' || (g % 200) AS ort"),
    "rech_k": (300_000, """'R' || (2000000 + g) AS renr, (4000001 + g)::bigint AS aufnr, to_char(date '2015-01-10' + (g / 90)::int, 'DD.MM.YYYY') AS redat, to_char(date '2015-02-10' + (g / 90)::int, 'DD.MM.YYYY') AS fldat,
        round((g % 9000) / 1.7, 2)::text AS brutto, CASE WHEN g % 6 = 0 THEN 'N' ELSE 'J' END AS bez_kz"""),
    "zahl": (250_000, "g::bigint AS id, 'R' || (2000000 + g) AS renr, round((g % 9000) / 1.7, 2) AS btr, to_char(date '2015-02-01' + (g / 90)::int, 'YYYY-MM-DD') AS dat"),
    "vertr": (40, "'M' || (g - 1) AS vtnr, 'Vertreter ' || g AS nm"),
}
LINKS = {
    "auf_k.kdnr": "kd_st.kdnr", "auf_p.aufnr": "auf_k.aufnr", "auf_p.artnr": "art_st.artnr", "art_st.lfnr": "lief_st.lfnr",
    "rech_k.aufnr": "auf_k.aufnr", "zahl.renr": "rech_k.renr", "kd_st.vtnr": "vertr.vtnr",
}
# Around them: copies, logs, imports, settings and tables nobody filled.
AROUND = [
    ("log_{n}", 300, "g::bigint AS id, 'job ' || (g % 9) AS job, now() - g * interval '1 hour' AS am, 'ok' AS txt"),
    ("imp_{n}", 120, "g AS zeile, 'wert ' || g AS f1, NULL::text AS f2, (g % 7)::text AS f3"),
    ("t{n}", 60, "'0' AS mandt, lpad(g::text, 2, '0') AS cd, 'Text ' || g AS txt"),
    ("zz_{n}", 0, "g AS id, ''::text AS bem, NULL::numeric AS wert"),
    ("stat_{n}", 200, "2015 + g % 11 AS jahr, 1 + g % 12 AS monat, (g * 13 % 977)::numeric AS ums"),
]


def make(dsn: str, tables: int) -> dict:
    drop(dsn)
    with psycopg.connect(dsn, autocommit=True) as conn:
        conn.execute(f"CREATE DATABASE {NAME}")
    with psycopg.connect(make_conninfo(dsn, dbname=NAME), autocommit=True) as conn:
        for table, (rows, columns) in MAIN.items():
            conn.execute(f"CREATE TABLE {table} AS SELECT {columns} FROM generate_series(1, {rows}::bigint) g")
        # Old copies, which hold the same numbers as the real ones.
        for table in ("kd_st", "auf_k", "art_st"):
            conn.execute(f"CREATE TABLE {table}_bak2019 AS SELECT * FROM {table} LIMIT {MAIN[table][0] // 4}")
        for n in range(max(0, tables - len(MAIN) - 3)):
            name, rows, columns = AROUND[n % len(AROUND)]
            conn.execute(f"CREATE TABLE {name.format(n=n)} AS SELECT {columns} FROM generate_series(1, {rows}::bigint) g")
        count = conn.execute("SELECT count(*) FROM information_schema.tables WHERE table_schema = 'public'").fetchone()[0]
    return {"database": NAME, "tables": count, "links": LINKS, "only_on_new_rows": {"auf_k.sts": "70"}}


def drop(dsn: str) -> None:
    with psycopg.connect(dsn, autocommit=True) as conn:
        conn.execute(f"DROP DATABASE IF EXISTS {NAME} WITH (FORCE)")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("dsn")
    parser.add_argument("--tables", type=int, default=600)
    parser.add_argument("--drop", action="store_true")
    given = parser.parse_args()
    if given.drop:
        drop(given.dsn)
    else:
        print(json.dumps(make(given.dsn, given.tables)))
