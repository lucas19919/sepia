"""Tries onboarding with a real model, on the second sample: samples/maritime.

The model reaches Sepia the way any endpoint would: Sepia calls `tests/fakes/model.py --relay`, and whoever is standing
in for the model reads each request and answers it, so this needs no API key. They see only what's in the requests, and
never samples/maritime/answers.sql.

    py -3 tests/fakes/model.py --relay --port 18993           # in the background
    py -3 tests/agent/onboarding_maritime.py prepare
    py -3 tests/agent/onboarding_maritime.py draft            # in the background, and answer it with `next` and `reply`
    py -3 tests/agent/onboarding_maritime.py show             # what a reviewer reads
    py -3 tests/agent/onboarding_maritime.py publish          # approves it all, publishes it and syncs it
    py -3 tests/agent/onboarding_maritime.py ask "QUESTION"   # the copilot, on the model the agent wrote, answered the same way
    py -3 tests/agent/onboarding_maritime.py answers          # the same questions, worked out by hand from the source
"""

import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EXE = ".exe" if os.name == "nt" else ""
WORKER = ROOT / "target" / "debug" / f"sepia-worker{EXE}"
ENGINE = ROOT / "target" / "debug" / f"sepia-engine{EXE}"
DB = "sepia_maritime"
STORE = f"host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname={DB}"
SOURCE = "host=127.0.0.1 port=55441 user=erp password=erp-dev dbname=maritime"
# The sanctions list, the list vendor's daily file, in the folder the seed writes it to.
LISTS = str(ROOT / "data" / "maritime" / "lists")
OUT = ROOT / "data" / "onboarding-maritime"
MODEL = OUT / "model"
RAW = OUT / "raw"
WORK = OUT / "work"
TOKEN = OUT / "token.txt"
RELAY = "http://127.0.0.1:18993/v1"
GOAL = "Find our shipments that touched a sanctioned vessel, or a vessel owned or managed by a sanctioned company or person, directly or through a ship-to-ship transfer, in the last 12 months."
ENV = {**os.environ, "SEPIA_SOURCE_ERP_DSN": SOURCE, "SEPIA_SOURCE_LISTS_DSN": LISTS, "SEPIA_STORE": STORE, "SEPIA_PYTHON": os.environ.get("SEPIA_PYTHON", "py -3" if os.name == "nt" else "python")}


def run(*args) -> dict:
    result = subprocess.run([str(a) for a in args], capture_output=True, text=True, env=ENV, encoding="utf-8", cwd=ROOT)
    if result.returncode != 0:
        raise SystemExit(f"{' '.join(str(a) for a in args[:4])}: {result.stdout}{result.stderr}")
    return json.loads(result.stdout.strip().splitlines()[-1])


def onboard(*args) -> dict:
    return run(WORKER, "onboard", *args, "--work", WORK)


def sql(query: str, database: str = DB) -> str:
    result = subprocess.run(["docker", "exec", "sepia-core-store-1", "psql", "-U", "sepia", "-d", database, "-At", "-c", query], capture_output=True, text=True, check=True)
    return result.stdout.strip()


def prepare():
    OUT.mkdir(parents=True, exist_ok=True)
    sql(f"DROP DATABASE IF EXISTS {DB} WITH (FORCE)", "postgres")
    sql(f"CREATE DATABASE {DB}", "postgres")
    subprocess.run(["py" if os.name == "nt" else "python", *(["-3"] if os.name == "nt" else []), str(ROOT / "samples" / "maritime" / "seed.py")], check=True, env=ENV)
    print(onboard("start", "firm", "--goal", GOAL, "--source", "erp=postgres", "--source", "lists=files"))
    print(onboard("profile", "firm"))
    print(onboard("endpoint", "firm", "--endpoint", "relay", "--url", RELAY, "--model", "standing-in", "--runs", "inside", "--highest-level", "restricted"))


def draft():
    print(json.dumps(onboard("draft", "firm"), indent=1))


def show():
    print(json.dumps(onboard("show", "firm"), indent=1, ensure_ascii=False))
    print(sql("SELECT count(*), sum(request_bytes), max(request_bytes) FROM sepia.model_calls WHERE job = 'modelling'"))


def publish():
    print(onboard("approve", "firm", "--by", "reviewer"))
    print(onboard("publish", "firm", "--by", "reviewer", "--out", MODEL))
    verdict = run(WORKER, "sync", MODEL, "--store", STORE, "--raw", RAW, "--python", ENV["SEPIA_PYTHON"])
    print(json.dumps(verdict["sync"]["types"], indent=1))
    result = subprocess.run([str(ENGINE), "ai", "add", str(MODEL), "relay", "--url", RELAY, "--model", "standing-in", "--runs", "inside", "--highest-level", "restricted"], capture_output=True, text=True, env=ENV, encoding="utf-8")
    print(result.stdout, result.stderr)
    result = subprocess.run([str(ENGINE), "ai", "assign", str(MODEL), "copilot", "relay"], capture_output=True, text=True, env=ENV, encoding="utf-8")
    print(result.stdout, result.stderr)
    # Someone at the top who holds every compartment the agent came up with, so nothing is hidden from the questions.
    compartments = re.findall(r"^compartments: \[(.*)\]", (MODEL / "ontology.yaml").read_text(encoding="utf-8"), re.M)
    args = ["--compartments", compartments[0].replace(" ", "")] if compartments and compartments[0].strip() else []
    token = subprocess.run([str(ENGINE), "actor", "add", str(MODEL), "finance_lead", "--kind", "person", "--level", "restricted", *args], capture_output=True, text=True, env=ENV, encoding="utf-8")
    TOKEN.write_text(token.stdout.strip())


def ask(question: str):
    result = subprocess.run([str(ENGINE), "ask", str(MODEL), question], capture_output=True, text=True, env={**ENV, "SEPIA_TOKEN": TOKEN.read_text().strip()}, encoding="utf-8")
    print(result.stdout, result.stderr)


def answers():
    text = (ROOT / "samples" / "maritime" / "answers.sql").read_text(encoding="utf-8")
    result = subprocess.run(["docker", "exec", "-i", "sepia-core-sample-erp-1", "psql", "-U", "erp", "-d", "maritime"], input=text, capture_output=True, text=True, encoding="utf-8")
    print(result.stdout, result.stderr)


if __name__ == "__main__":
    command = sys.argv[1]
    if command == "ask":
        ask(sys.argv[2])
    else:
        {"prepare": prepare, "draft": draft, "show": show, "publish": publish, "answers": answers}[command]()
