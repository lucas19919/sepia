"""The screening showcase on maritime (SHOWCASE.md), from a fresh install to its measured result. It runs in Sepia's own
image, on the stack its compose.yaml starts:

    docker compose -f compose.yaml -f samples/maritime/showcase/compose.yaml run --rm showcase

It sets up what a firm would in Settings and Agents, through Sepia's own API as the people who'd do it: a screening
analyst cleared for confidential records and the screening compartment, a member of staff cleared for internal records,
the screening team that owns sanctions hits, and a goal agent that looks for exposure no rule catches. Then the analyst
reviews the near matches Sepia suggested across types, confirming three and rejecting a homonym; screening follows the
new links at once. Each hit is shown at its path's clearance, so the member of staff sees the hits through vessels and
companies and not the two through a person. The agent finds a shipment controlled in aggregate by listed parties, opens
one piece of work with its path, and opens nothing new a day later. Every figure is printed with the read that gives
it, at both people's clearances, checked against `answers.sql`.

What stands in for what, so nothing leaves this machine:
- The agent's model is `model.py`, which makes the same reads on every run. It isn't a model's judgement.
- The sanctions list is the sample's, shaped like an OpenSanctions export, and made up, as is everything else.

It runs once on an install. `docker compose down -v` with the same files forgets everything, to run it again.
"""

import json
import os
import secrets
import subprocess
import sys
import time
import urllib.error
import urllib.request
from http.cookies import SimpleCookie

import psycopg

SEPIA = os.environ.get("SEPIA_URL", "http://127.0.0.1:8787")
MODEL = "data/model"
HERE = os.path.dirname(os.path.abspath(__file__))
ANSWERS = os.path.join(HERE, "..", "answers.sql")

LENA = ("lena", "restricted", ["screening"], "Lena, head of compliance, who runs Sepia")
NADIA = ("nadia", "confidential", ["screening"], "Nadia, screening analyst")
TOM = ("tom", "internal", [], "Tom, chartering, internal staff")

WATCHER_TASK = "Find shipments exposed to sanctions that no rule caught, and open one piece of work for each with the path that shows it."
# What a person decides on each suggestion, by the record the list entry may be (answers.sql, query 8).
DECISIONS = {
    "Company/erp:C1164": ("confirm", "The same company: the list misspells Thalassa, and both are Liberian."),
    "Vessel/erp:100152": ("confirm", "The list's IMO has two digits the wrong way round and fails its check digit; the name is a transliteration."),
    "Person/erp:5017": ("confirm", "The same man: the birth date matches, written two ways, and the name is a transliteration."),
    "Person/erp:5044": ("reject", "A namesake: our Ivan Sokolov was born decades after the listed one."),
}


def say(text: str = ""):
    print(text, flush=True)


def stop(text: str):
    say(f"showcase: {text}")
    sys.exit(1)


class Sepia:
    """Sepia's HTTP API as one person: with a token, or signed in with a password as the browser is."""

    def __init__(self, who: str, token: str | None = None, password: str | None = None):
        self.who, self.token, self.cookie = who, token, None
        if password is not None:
            request = urllib.request.Request(f"{SEPIA}/api/sign-in", json.dumps({"name": who, "password": password}).encode(), {"Content-Type": "application/json", "X-Sepia": "1"})
            with urllib.request.urlopen(request, timeout=60) as answer:
                jar = SimpleCookie(answer.headers.get("Set-Cookie"))
                self.cookie = "; ".join(f"{k}={v.value}" for k, v in jar.items())

    def send(self, method: str, path: str, body=None):
        headers = {"Content-Type": "application/json"}
        if self.token:
            headers["Authorization"] = f"Bearer {self.token}"
        else:
            headers["Cookie"] = self.cookie
            headers["X-Sepia"] = "1"
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(f"{SEPIA}{path}", data, headers, method=method)
        try:
            with urllib.request.urlopen(request, timeout=600) as answer:
                return json.load(answer)
        except urllib.error.HTTPError as e:
            return json.loads(e.read() or b"{}")

    def call(self, tool: str, args: dict):
        return self.send("POST", f"/tools/{tool}", args)

    def settle(self, change: dict):
        done = self.send("POST", "/api/settings", change)
        if done.get("error"):
            stop(f"Settings refused `{change['do']}`: {done.get('message')}")
        return done


def run(*command: str, stdin: str | None = None) -> str:
    """A command in Sepia's image, such as the agents' round. What it prints is returned, and it stops the showcase if it
    fails, saying only that, since what it prints can quote the store."""
    done = subprocess.run(command, input=stdin, capture_output=True, text=True)
    if done.returncode != 0:
        stop(f"`{' '.join(command[:2])}` failed, so the showcase stops. Its log is in `docker compose logs sepia`, or run the step again by hand.")
    return done.stdout


def last_json(text: str) -> dict:
    lines = [line for line in text.strip().splitlines() if line.startswith("{")]
    return json.loads(lines[-1]) if lines else {}


def wait_for_sepia():
    say("Waiting for Sepia, and for the sample's first sync, which take a few minutes on a fresh install.")
    started = time.time()
    while time.time() - started < 1800:
        synced = subprocess.run([sys.executable, "deploy/sample.py", "synced"], capture_output=True).returncode == 0
        try:
            with urllib.request.urlopen(f"{SEPIA}/api/first-run", timeout=10):
                answering = True
        except (urllib.error.URLError, OSError):
            answering = False
        if synced and answering:
            return
        time.sleep(5)
    stop("Sepia didn't finish its first sync within 30 minutes. `docker compose logs sepia` says why.")


def cite(tool: str, args: dict, part: str | None = None) -> str:
    return f"[{tool} {json.dumps(args, separators=(',', ':'))}{' ' + part if part else ''}]"


def erp():
    return psycopg.connect(os.environ["SEPIA_SOURCE_ERP_DSN"])


def answers() -> str:
    return open(ANSWERS, encoding="utf-8").read()


def key_hits() -> list[tuple[str, str]]:
    """Query 1 of answers.sql: each hit's booking, and what finding it needs."""
    text = answers()
    setup = text[text.index("CREATE EXTENSION"):text.index("-- 1. The hits")]
    query = text[text.index("WITH RECURSIVE"):text.index("ORDER BY needs, loaded;") + len("ORDER BY needs, loaded")]
    with erp() as conn:
        conn.execute(setup)
        return [(r[0], r[3]) for r in conn.execute(query).fetchall()]


def key_column(start: str) -> list:
    text = answers()
    at = text.index(start)
    with erp() as conn:
        return [r[0] for r in conn.execute(text[at:text.index(";", at)]).fetchall()]


def tonnes(bookings) -> int:
    with erp() as conn:
        return int(conn.execute("SELECT coalesce(sum(qty_mt), 0) FROM bkg_hdr WHERE bkg_no = ANY(%s)", (list(bookings),)).fetchone()[0])


def hits(person: Sepia) -> tuple[set, int, float]:
    """The bookings a person sees a hit on, how many their counts say, and the tonnes on them, as `flags` gives them."""
    listed = person.call("flags", {"type": "Shipment", "rule": "touched_sanctions", "limit": 200})
    ids = [f["object"].split("/", 1)[1] for f in listed.get("flags", [])]
    read = person.call("query", {"type": "Shipment", "ids": ids, "fields": ["booking_number"], "limit": 200}) if ids else {"records": []}
    seen = {r["fields"]["booking_number"] for r in read.get("records", [])}
    counts = person.call("flags", {"type": "Shipment", "counts": True}).get("counts", [])
    mine = next((c for c in counts if c.get("rule") == "touched_sanctions"), {})
    value = mine.get("value")
    value = value.get("value", value.get("amount")) if isinstance(value, dict) else value
    # What's at stake on a rule's signals needs everything the rule reads, so it's None for someone cleared for less.
    return seen, mine.get("open", 0), None if value is None else float(value)


def shown(value) -> str:
    return "no tonnes shown, since what's at stake on a hit needs what the rule reads, people included" if value is None else f"{value:,.0f} tonnes of our cargo on them"


def same(label: str, shown, key) -> bool:
    ok = shown == key
    say(f"      answer key, {label}: {key if not isinstance(key, set) else len(key)}: {'the same' if ok else f'NOT THE SAME as {shown}'}")
    return ok


def main() -> int:
    started = time.time()
    wait_for_sepia()
    started_with = open("data/sample").read().strip() if os.path.exists("data/sample") else None
    if started_with != "maritime":
        stop("This install didn't start with maritime. Run `docker compose down -v` with the showcase's files, then this again.")
    model = subprocess.Popen([sys.executable, os.path.join(HERE, "model.py")], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    model_port = json.loads(model.stdout.readline())["port"]
    passwords = {who: os.environ.get("SHOWCASE_PASSWORD") or secrets.token_urlsafe(12) for who, _, _, _ in (LENA, NADIA, TOM)}

    say("\n1. People, the screening team and routing, in Settings")
    made = subprocess.run(["sepia-engine", "actor", "add", MODEL, LENA[0], "--kind", "person", "--level", LENA[1], "--compartments", ",".join(LENA[2])], capture_output=True, text=True)
    if made.returncode != 0:
        stop("The showcase has run on this install already. Run `docker compose down -v` with the showcase's files, then this again, to start from nothing.")
    lena = Sepia(LENA[0], token=made.stdout.strip().splitlines()[-1])
    run("sepia-engine", "person", "password", MODEL, LENA[0], stdin=passwords[LENA[0]] + "\n")
    for who, level, compartments, _ in (NADIA, TOM):
        lena.settle({"do": "add_person", "id": who, "level": level, "compartments": compartments, "password": passwords[who]})
    lena.settle({"do": "add_team", "id": "screening", "name": "Screening"})
    lena.settle({"do": "add_member", "id": "screening", "person": "nadia"})
    routed = lena.settle({"do": "set_routing", "rule": "Shipment.touched_sanctions", "owner_kind": "team", "owner": "screening", "due_days": 2})
    say(f"   Sanctions hits go to the screening team, due in 2 days: {routed.get('assigned')} open ones assigned")
    nadia, tom = Sepia(NADIA[0], password=passwords["nadia"]), Sepia(TOM[0], password=passwords["tom"])
    readers = ((nadia, NADIA[3]), (tom, TOM[3]))
    ok = True

    say("\n2. Before: the hits each person sees, checked against answers.sql")
    key = key_hits()
    every = {b for b, _ in key}
    by_person = set(key_column("WITH by_person"))
    with erp() as conn:
        # BLUE HERON is found by its old name, from its name history, with no near match to confirm.
        renamed = {r[0] for r in conn.execute("SELECT bkg_no FROM bkg_hdr WHERE vsl_id = 100134").fetchall()}
    blue_heron = {b for b, needs in key if needs == "name match" and b in renamed}
    waiting = {b for b, needs in key if "name match" in needs} - blue_heron
    say(f"   The answer key has {len(every)} hits; {len(waiting)} need a near match a person confirms, and {len(by_person)} run only through a person.")
    before = {}
    for person, label in readers:
        seen, counted, value = hits(person)
        want = every - waiting - (by_person if person.who == "tom" else set())
        before[person.who] = (seen, value)
        say(f"   {label}: {len(seen)} hits, {shown(value)} {cite('flags', {'type': 'Shipment', 'rule': 'touched_sanctions'})}")
        ok = same("hits", seen, want) and ok
        ok = same("hits counted", counted, len(want)) and ok
        if person.who == "tom":
            ok = same("tonnes shown to someone not cleared for people", value, None) and ok
        else:
            ok = same("tonnes", None if value is None else round(value), tonnes(want)) and ok

    say("\n3. Nadia reviews the near matches Sepia suggested, in Decisions")
    for person, label in readers:
        queue = person.call("decisions", {"kind": "match", "limit": 50}).get("choices", [])
        say(f"   {label} sees {len(queue)} possible matches {cite('decisions', {'kind': 'match'})}")
        if person.who == "tom":
            ok = same("possible matches with no person in them", sum(1 for c in queue if not any(r["object"].startswith("Person/") for r in c["records"])), len(queue)) and ok
    review_started = time.time()
    decided = 0
    for choice in nadia.call("decisions", {"kind": "match", "limit": 50}).get("choices", []):
        to = choice["records"][1]["object"]
        if to not in DECISIONS:
            continue
        nadia.call("possible_match", {"id": choice["opens"]["match"]})
        decision, why = DECISIONS[to]
        done = nadia.call("decide_match", {"id": choice["opens"]["match"], "decision": decision, "note": why})
        if done.get("error"):
            stop(f"Nadia's decision on {to} was refused: {done.get('message')}")
        decided += 1
        opened = f", and screening opened {done.get('signals_opened')} signals" if decision == "confirm" else ""
        say(f"   {decision}ed: {choice['title']}: {choice['records'][0]['title']} and {choice['records'][1]['title']}{opened}")
    ok = same("decisions", decided, len(DECISIONS)) and ok
    review_seconds = time.time() - review_started

    say("\n4. After: the hits each person sees, at their path's clearance")
    after = {}
    for person, label in readers:
        seen, counted, value = hits(person)
        want = every - (by_person if person.who == "tom" else set())
        after[person.who] = (seen, value)
        tonnage = "no tonnes shown" if value is None else f"{value:,.0f} tonnes on them, from {before[person.who][1]:,.0f}"
        say(f"   {label}: {len(seen)} hits, from {len(before[person.who][0])}; {tonnage} {cite('flags', {'type': 'Shipment', 'rule': 'touched_sanctions'})}")
        ok = same("hits", seen, want) and ok
        ok = same("hits counted", counted, len(want)) and ok
        if person.who == "nadia":
            ok = same("tonnes", None if value is None else round(value), tonnes(want)) and ok
    inbox = nadia.call("work", {"limit": 100})
    say(f"   The screening team's inbox holds {inbox.get('total')} hits, each due in 2 days {cite('work', {})}")
    ok = same("hits in the inbox", inbox.get("total"), len(every)) and ok

    say("\n5. A goal agent looks for exposure no rule catches, on the stand-in model")
    lena.settle({"do": "add_endpoint", "id": "stand-in", "url": f"http://127.0.0.1:{model_port}/v1", "model": "stand-in", "runs": "inside", "highest_level": "confidential", "compartments": ["screening"]})
    agent = {"id": "watcher", "task": WATCHER_TASK, "level": "confidential", "compartments": ["screening"], "trigger": {"goal": True, "every_minutes": 1440, "most_per_day": 2}, "endpoint": "stand-in", "most_steps": 6}
    created = lena.send("POST", "/api/agents", agent)
    if created.get("error"):
        stop(f"The agent couldn't be made: {created.get('message')}")
    run("sepia-engine", "agents", MODEL, "--once")
    found = lena.call("work", {"owner": "agent:watcher", "limit": 20})
    aggregate = key_column("WITH exposed_owner")
    say(f"   watcher opened {found.get('total')} piece of work {cite('work', {'owner': 'agent:watcher'})}")
    for item in found.get("work", []):
        say(f"      {item.get('title')}, on {item.get('object')}")
    ok = same("shipments exposed through stakes no rule adds up", found.get("total"), len(aggregate)) and ok
    with psycopg.connect(os.environ["SEPIA_STORE"]) as store:
        store.execute("UPDATE sepia.agents SET looked_at = now() - interval '1 day' WHERE id = 'watcher'")
    run("sepia-engine", "agents", MODEL, "--once")
    again = lena.call("work", {"owner": "agent:watcher", "limit": 20})
    say(f"   A day later it runs again: {again.get('total')} piece of work, the same, with a note that it found it again")
    ok = same("work after a second run", again.get("total"), len(aggregate)) and ok

    say("\n6. A board, shared with Tom, who sees it at his clearance")
    board = nadia.send("POST", "/api/dashboards", {"title": "Sanctions screening"})
    for kind, title, source in (
        ("flags", "Open signals", {"tool": "flags", "args": {"type": "Shipment", "counts": True}}),
        ("table", "Exposed shipments", {"tool": "query", "args": {"type": "Shipment", "filter": "sanctions_hit", "fields": ["booking_number", "vessel", "loaded_on", "quantity"]}}),
    ):
        pinned = nadia.send("POST", "/api/dashboards/pin", {"dashboard": board.get("id"), "kind": kind, "title": title, "source": source})
        if pinned.get("error"):
            say(f"   `{title}` wasn't added: {pinned.get('message')}")
    shared = nadia.call("share", {"board": board.get("id"), "person": "tom"})
    say(f"   Board {board.get('id')}, Sanctions screening{'' if shared.get('error') else ', shared with Tom'}")

    found_now = len(after["nadia"][0]) + len(aggregate)
    known = len(every) + len(aggregate)
    say("\n7. The measured result")
    say(f"   Coverage: Nadia sees {len(before['nadia'][0])} of the {known} exposed shipments before, and {found_now} after: the {len(waiting)} that needed a near match, and the one no rule catches.")
    say(f"   Risk: {before['nadia'][1]:,.0f} tonnes of our cargo on hits she could see before, {after['nadia'][1]:,.0f} after, and {tonnes(aggregate):,.0f} more on the shipment the agent found.")
    say(f"   A person's part: {decided} decisions on near matches, each from one read, in {review_seconds:.0f} s here; without Sepia, someone compares every vessel, company and person by name against every list entry.")
    say(f"   Tom, at internal, sees {len(after['tom'][0])} hits: those through vessels and companies, never the {len(by_person)} that run through a person.")
    say(f"   The showcase took {time.time() - started:.0f} s, from a synced install.")

    say("\nSign in at http://localhost:8080 (or your SEPIA_PORT) to see it:")
    for who, _, _, label in (LENA, NADIA, TOM):
        say(f"   {who}: {passwords[who]}   {label}")
    say("Home, Work and Decisions hold the screening team's hits, a record a match was confirmed on says who confirmed it and why, and Analyse holds the board.")
    model.stdin.close()
    if not ok:
        stop("Sepia's figures and answers.sql disagree. That's a bug: please report it with this output.")
    say("\nEvery figure matches the answer key.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
