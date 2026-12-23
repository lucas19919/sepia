"""Gets a sample's source ready the first time Sepia starts in Docker, and says whether the store has been synced.

    python deploy/sample.py source SAMPLE    # makes the sample's databases and seeds them, unless they're seeded already
    python deploy/sample.py synced           # exits 0 if the store has a sync, and 1 if not

Each source's login comes from SEPIA_SOURCE_<SOURCE>_DSN, the same variable Sepia reads, and none is printed. What a
database or seed says on failure isn't printed either, since it can quote the login.
"""

import os
import subprocess
import sys

import psycopg
from psycopg.conninfo import conninfo_to_dict, make_conninfo

# The database sources each sample reads, in the order its seed takes them.
SAMPLES = {"unseen": ["ERP"], "maritime": ["ERP"], "adventureworks": ["ERP"], "crm": []}
# A sample's list read from a folder, the source whose login names it, and the file its seed writes there. Maritime's
# seed also writes the list into a database of its own beside the ERP's, `<erp>_lists`, which its answer key reads.
FOLDERS = {"maritime": ("LISTS", "targets.simple.csv")}
# Samples restored from a dump by a seed of their own beside the stack, which this only waits for. AdventureWorks' is
# samples/adventureworks/showcase/seed.sh, which its showcase's compose.yaml runs.
RESTORED = {"adventureworks"}
# Samples whose systems are local servers their showcase starts beside Sepia and seeds itself, so this only checks their
# logins are set. crm's are sales and billing, shaped like Salesforce and Stripe (samples/crm/showcase/serve.sh).
SERVED = {"crm": ["CRM", "BILLING"]}


def login(source):
    dsn = os.environ.get(f"SEPIA_SOURCE_{source}_DSN")
    if not dsn:
        sys.exit(f"Set SEPIA_SOURCE_{source}_DSN to the sample's {source.lower()} database, as compose.yaml does.")
    return dsn


def has_tables(dsn):
    """Whether the database is there and has tables, in any schema of its own. False if it isn't there yet."""
    try:
        with psycopg.connect(dsn) as conn:
            return conn.execute("SELECT count(*) FROM information_schema.tables WHERE table_schema NOT IN ('pg_catalog', 'information_schema')").fetchone()[0] > 0
    except psycopg.OperationalError:
        return False


def make_database(dsn):
    name = conninfo_to_dict(dsn).get("dbname")
    try:
        with psycopg.connect(make_conninfo(dsn, dbname="postgres"), autocommit=True) as admin:
            if not admin.execute("SELECT 1 FROM pg_database WHERE datname = %s", (name,)).fetchone():
                admin.execute(f'CREATE DATABASE "{name}"')
    except psycopg.Error:
        sys.exit(f"The sample's database `{name}` couldn't be made. Check the sample-erp container is running, and that its login in the environment is right.")


def source(sample):
    if sample not in SAMPLES:
        sys.exit(f"There's no sample called `{sample}` to start with. Set SEPIA_SAMPLE to one of {', '.join(SAMPLES)}.")
    if sample in SERVED:
        for system in SERVED[sample]:
            login(system)
        return
    dsns = [login(s) for s in SAMPLES[sample]]
    folder_args, file = [], None
    if sample in FOLDERS:
        variable, name = FOLDERS[sample]
        folder = login(variable)
        file = os.path.join(folder, name)
        dsns.append(make_conninfo(dsns[0], dbname=f"{conninfo_to_dict(dsns[0]).get('dbname')}_lists"))
        folder_args = ["--lists-folder", folder]
    if all(has_tables(dsn) for dsn in dsns):
        if file and not os.path.isfile(file):
            # Only the list's file is missing, so only it is written, and no database is touched.
            run_seed(sample, ["--lists-only", folder_args[1]])
        return
    if sample in RESTORED:
        sys.exit(f"The {sample} sample's source isn't restored. Start it with its showcase's compose file, as samples/{sample}/SHOWCASE.md says.")
    for dsn in dsns:
        make_database(dsn)
    print(f"sepia: seeding the {sample} sample's source, which takes a few seconds", flush=True)
    run_seed(sample, [*folder_args, *dsns])


def run_seed(sample, args):
    seeded = subprocess.run([sys.executable, f"samples/{sample}/seed.py", *args], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if seeded.returncode != 0:
        sys.exit(f"The {sample} sample's source couldn't be seeded. Run `docker compose down -v` and start again.")


def synced():
    try:
        with psycopg.connect(os.environ["SEPIA_STORE"]) as conn:
            return conn.execute("SELECT 1 FROM sepia.syncs LIMIT 1").fetchone() is not None
    except (psycopg.Error, KeyError):
        return False


if __name__ == "__main__":
    if sys.argv[1:2] == ["source"] and len(sys.argv) == 3:
        source(sys.argv[2])
    elif sys.argv[1:] == ["synced"]:
        sys.exit(0 if synced() else 1)
    else:
        sys.exit(__doc__)
