"""Tries the reasoning loop with a real model, on a throwaway copy of the synced AdventureWorks store.

The model reaches Sepia the way any endpoint would: Sepia calls `tests/fakes/model.py --relay`, and whoever is standing
in for the model reads each request and answers it, so this needs no API key. An API key would do just as well: point
`relay` at a real endpoint in AI setup, and leave out the relay.

    py -3 tests/fakes/model.py --relay --port 18991      # in the background
    py -3 tests/agent/reasoning.py prepare
    py -3 tests/agent/reasoning.py ask                   # then answer its requests with `next` and `reply`
    py -3 tests/agent/reasoning.py agents                # the same
    py -3 tests/agent/reasoning.py report

Each question has an answer worked out here in SQL written by hand, and `report` puts them side by side.
"""

import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ENGINE = ROOT / "target" / "debug" / ("sepia-engine.exe" if os.name == "nt" else "sepia-engine")
MODEL = str(ROOT / "samples" / "adventureworks")
DB = "sepia_try"
STORE = f"host=127.0.0.1 port=55440 user=sepia password=sepia-dev dbname={DB}"
OUT = ROOT / "data" / "try"
TOKENS = OUT / "tokens.json"
ANSWERS = OUT / "answers.jsonl"
RELAY = "http://127.0.0.1:18991/v1"

LINE_OPEN = """
    l.received_qty < l.order_qty + l.rejected_qty AND NOT l._source_missing AND o.status IN ('pending', 'approved')
"""
LINES = """
    objects."OrderLine" l
    JOIN sepia.links lo ON lo.from_type = 'OrderLine' AND lo.link = 'order' AND lo.from_id = l._id
    JOIN objects."PurchaseOrder" o ON o._id = lo.to_id
"""

QUESTIONS = [
    ("dana", "Which supplier have we placed the most orders with, and how many?",
     """SELECT s.name, count(*) FROM objects."PurchaseOrder" o JOIN sepia.links ls ON ls.from_type = 'PurchaseOrder' AND ls.link = 'supplier' AND ls.from_id = o._id
        JOIN objects."Supplier" s ON s._id = ls.to_id GROUP BY 1 ORDER BY 2 DESC, 1 LIMIT 3"""),
    ("dana", "How much is the total value of the order lines we're still waiting for goods on?",
     f"""SELECT l.unit_price__currency, sum(l.unit_price__amount * l.order_qty) FROM {LINES} WHERE {LINE_OPEN} GROUP BY 1"""),
    ("dana", "Wie viele offene Bestellpositionen haben wir?",
     f"""SELECT count(*) FROM {LINES} WHERE {LINE_OPEN}"""),
    ("dana", "How many deliveries are late right now? Which line is the latest, how many days late is it, and who is it with?",
     None),
    ("pat", "What do we pay for the parts on order line that's most overdue? I need the price.", None),
    ("pat", "Is Merit Bikes on our supplier list, and what's their credit rating?", None),
]


def sql(query: str, database: str = DB) -> str:
    result = subprocess.run(["docker", "exec", "sepia-core-store-1", "psql", "-U", "sepia", "-d", database, "-At", "-c", query], capture_output=True, text=True, check=True)
    return result.stdout.strip()


def engine(*args, token: str | None = None) -> str:
    env = {**os.environ, "SEPIA_STORE": STORE}
    if token:
        env["SEPIA_TOKEN"] = token
    result = subprocess.run([str(ENGINE), *args], capture_output=True, text=True, env=env, encoding="utf-8")
    if result.returncode != 0:
        raise SystemExit(f"{' '.join(args)}: {result.stderr}")
    return result.stdout.strip()


def prepare():
    OUT.mkdir(parents=True, exist_ok=True)
    sql(f"DROP DATABASE IF EXISTS {DB} WITH (FORCE)", "postgres")
    sql(f"CREATE DATABASE {DB} TEMPLATE sepia", "postgres")
    tokens = {
        "dana": engine("actor", "add", MODEL, "dana", "--kind", "person", "--level", "confidential", "--compartments", "procurement,finance"),
        "pat": engine("actor", "add", MODEL, "pat", "--kind", "person", "--level", "internal", "--compartments", "procurement"),
        "chaser": engine("actor", "add", MODEL, "chaser", "--kind", "agent", "--level", "internal", "--compartments", "procurement"),
    }
    TOKENS.write_text(json.dumps(tokens))
    engine("ai", "add", MODEL, "relay", "--url", RELAY, "--model", "standing-in", "--runs", "inside", "--highest-level", "confidential")
    engine("ai", "assign", MODEL, "copilot", "relay")
    engine("ai", "assign", MODEL, "agent:chaser", "relay")
    engine("agent", "set", MODEL, "chaser", "--task", "You chase late deliveries. When a line is late, look at it, and if nobody has asked its supplier for a date recently, ask for one. If it isn't worth asking, say why.", "--handles", "OrderLine.delivery_late", "--most-steps", "8")
    ANSWERS.write_text("")
    print("Ready.")


def ask():
    tokens = json.loads(TOKENS.read_text())
    for who, question, _ in QUESTIONS:
        reply = engine("ask", MODEL, question, token=tokens[who])
        with ANSWERS.open("a", encoding="utf-8") as f:
            f.write(json.dumps({"who": who, "question": question, "reply": json.loads(reply)}, ensure_ascii=False) + "\n")
        print(f"{question}\n  {json.loads(reply).get('state')}", flush=True)


def agents():
    # Only a few, so a run stays short: the two latest lines the agent can see, and it'd do the rest the same way.
    sql("""UPDATE sepia.flags SET closed_at = now() WHERE rule = 'delivery_late' AND closed_at IS NULL AND id NOT IN (
             SELECT f.id FROM sepia.flags f JOIN objects."OrderLine" l ON l._id = f.object_id WHERE f.rule = 'delivery_late' AND f.closed_at IS NULL AND l._level <= 1 ORDER BY l.due_date, f.id LIMIT 2)""")
    print(engine("agents", MODEL, "--once"))


def report():
    print("# Questions\n")
    truths = {q: t for _, q, t in QUESTIONS}
    for line in ANSWERS.read_text(encoding="utf-8").splitlines():
        entry = json.loads(line)
        reply = entry["reply"]
        print(f"## {entry['who']}: {entry['question']}")
        print(f"state: {reply.get('state')}")
        print(f"answer: {reply.get('text') or reply.get('problem')}")
        for fact in reply.get("facts", []):
            source = fact["source"]
            print(f"  [{fact['id']}] {fact['shown']}  from {source['tool']} {json.dumps(source['args'], ensure_ascii=False)} {source['path']}  objects={source['objects']}")
        if reply.get("some_values_were_withheld"):
            print("  some values were withheld")
        if truths.get(entry["question"]):
            print(f"by hand: {sql(truths[entry['question']]).replace(chr(10), '; ')}")
        session = reply.get("session")
        if session:
            print(f"turns: {sql(f'SELECT count(*) FROM sepia.model_calls WHERE session_id = {session}')}, refused and sent back: {sql(f'''SELECT count(*) FROM sepia.session_steps WHERE session_id = {session} AND message::text LIKE '%not_grounded%' ''')}")
        print()
    print("# Agent\n")
    print(sql("SELECT id, flag_id, state, answer->>'text', problem FROM sepia.sessions WHERE kind = 'agent' ORDER BY id"))
    print("\nruns:")
    print(sql("SELECT id, action, state, object_id, reason, evidence IS NOT NULL FROM sepia.runs ORDER BY id"))
    print("\noutbox:")
    print(sql("SELECT run_id, system, operation, params::text FROM sepia.outbox ORDER BY run_id"))
    print("\nwhat went to the model:")
    print(sql("SELECT job, count(*), sum(request_bytes), max(request_bytes), min(outcome), max(outcome) FROM sepia.model_calls GROUP BY 1"))


if __name__ == "__main__":
    {"prepare": prepare, "ask": ask, "agents": agents, "report": report}[sys.argv[1]]()
