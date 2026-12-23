"""The order-to-cash showcase on the unseen sample (SHOWCASE.md), from a fresh install to its measured result. It runs in
Sepia's own image, beside the install compose.yaml starts:

    docker compose -f compose.yaml -f samples/unseen/showcase/compose.yaml run --rm showcase

It sets up what a firm would in Settings and Agents, through Sepia's own API as the people who'd do it: a finance
senior and a finance clerk, the receivables team that owns overdue invoices, an agent that sends reminders within a
daily limit and a spend cap and leaves 20% of them alone, and a board. Then it runs the agent, has the senior approve
what waits for a person, sends the reminders through the outbox to a local mail server that keeps them, lets the
sample's customers pay (`customers.py`, which moves time on 90 days), syncs, and prints every measure with the read
that gives it again, at both people's clearances, checked against `answers.sql`.

What stands in for what, so nothing leaves this machine:
- The agent's model is `model.py`, which proposes the reminder on every piece of work. It isn't a model's judgement.
- The mail server is the fake in `tests/fakes/mail.py`, which keeps what it's sent. No mail leaves it.
- The customers and their payments are `customers.py`'s, and made up.

It runs once on an install. `docker compose down -v` forgets everything, to run it again from nothing.
"""

import json
import os
import re
import secrets
import subprocess
import sys
import time
import urllib.error
import urllib.request
from datetime import date
from http.cookies import SimpleCookie

import psycopg

SEPIA = os.environ.get("SEPIA_URL", "http://sepia:8787")
MODEL = "data/model"
DAYS = 90
HERE = os.path.dirname(os.path.abspath(__file__))
ANSWERS = os.path.join(HERE, "..", "answers.sql")

# The people, at the clearances the story needs. Lena runs Sepia, and the agent works for her.
LENA = ("lena", "restricted", "Lena, who runs receivables and Sepia")
IDA = ("ida", "confidential", "Ida, finance senior")
TOM = ("tom", "internal", "Tom, finance clerk")

TASK = (
    "Send a payment reminder for each overdue invoice whose signal you're given, unless one went to the customer in the "
    "last 7 days. Don't write a note. If Sepia refuses the reminder, leave the invoice for a person."
)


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


def run(*command: str, env: dict | None = None, stdin: str | None = None) -> str:
    """A command in Sepia's image, such as the worker. What it prints is returned, and it stops the showcase if it
    fails, saying only that, since what a sync prints can quote the store."""
    done = subprocess.run(command, input=stdin, capture_output=True, text=True, env={**os.environ, **(env or {})})
    if done.returncode != 0:
        stop(f"`{' '.join(command[:2])}` failed, so the showcase stops. Its log is in `docker compose logs sepia`, or run the step again by hand.")
    return done.stdout


def last_json(text: str) -> dict:
    lines = [line for line in text.strip().splitlines() if line.startswith("{")]
    return json.loads(lines[-1]) if lines else {}


def helper(*command: str) -> tuple[subprocess.Popen, dict]:
    """A helper that prints its ports and runs until its stdin closes."""
    process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    return process, json.loads(process.stdout.readline())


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


def money(totals) -> str:
    if not totals:
        return "nothing"
    if isinstance(totals, dict):
        totals = [totals]
    return " and ".join(f"{t['currency']} {float(t['amount']):,.2f}" for t in totals if isinstance(t, dict))


def cite(tool: str, args: dict, part: str | None = None) -> str:
    return f"[{tool} {json.dumps(args, separators=(',', ':'))}{' ' + part if part else ''}]"


def answer_key(number: int) -> str:
    """Query `number` of answers.sql, with its psql variables left to fill."""
    text = open(ANSWERS, encoding="utf-8").read()
    start = text.index(f"-- {number}. ")
    return text[text.index("SELECT", start):text.index(";", start)]


def keyed(sql: str, **values) -> str:
    for name, value in values.items():
        sql = sql.replace(f":'{name}'", "'" + str(value).replace("'", "''") + "'")
    return sql


def at_stake(person: Sepia):
    args = {"type": "Invoice", "counts": True}
    counts = person.call("flags", args)
    row = next((c for c in counts.get("counts", []) if c.get("rule") == "overdue"), {})
    return row.get("open", 0), money(row.get("value")), cite("flags", args)


def overdue_with_dunning(person: Sepia):
    every = {"type": "Invoice", "filter": "is_overdue", "limit": 1, "fields": []}
    reminded = {"type": "Invoice", "filter": "is_overdue && dunning_level > 0", "limit": 1, "fields": []}
    return person.call("query", every).get("total"), person.call("query", reminded).get("total"), cite("query", reminded)


def chaser_of(value: dict) -> dict:
    """The agent's groups in a reader's `value`."""
    measure = (value.get("measures") or [{}])[0]
    return next((a for a in measure.get("agents", []) if a.get("agent") == "chaser"), {})


def days(value) -> str:
    return "nothing yet" if value is None else f"{float(value):.1f} days"


def stake_of(figure) -> str:
    stake = (figure or {}).get("at_stake") or []
    return money(stake[0].get("total")) if stake else "nothing"


def checked(person: Sepia, chaser: dict, baseline: dict) -> bool:
    """Whether the reader's figures are what answers.sql gives from the order system itself."""
    key_accounts = str(person.who != "tom").lower()
    ok = True
    with psycopg.connect(os.environ["SEPIA_SOURCE_ERP_DSN"]) as erp:
        for part in ("worked", "held_out"):
            figure = chaser.get(part, {})
            numbers = "{" + ",".join(i.split(":", 1)[1] for i in figure.get("ids", [])) + "}"
            invoices, paid, key_days, _ = erp.execute(keyed(answer_key(6), invoices=numbers, key_accounts=key_accounts)).fetchone()
            shown = figure.get("value")
            same = invoices == figure.get("count") and not figure.get("more") and (key_days is None) == (shown is None) and (key_days is None or abs(float(key_days) - float(shown)) < 0.01)
            say(f"      answer key, {part.replace('_', ' ')}: {invoices} invoices, {paid} paid, {days(key_days)}: {'the same' if same else 'NOT THE SAME'}")
            ok = ok and same
        b = baseline.get("before", {})
        invoices, key_days = erp.execute(keyed(answer_key(7), first_read=baseline.get("sepia_since"), key_accounts=key_accounts)).fetchone()
        same = invoices == b.get("count") and b.get("value") is not None and abs(float(key_days) - float(b["value"])) < 0.01
        say(f"      answer key, before Sepia: {invoices} invoices, {days(key_days)}: {'the same' if same else 'NOT THE SAME'}")
    return ok and same


def main() -> int:
    wait_for_sepia()
    started_with = open("data/sample").read().strip() if os.path.exists("data/sample") else None
    if started_with != "unseen":
        stop("This install didn't start with the unseen sample. Run `docker compose down -v`, then this again.")

    # The helpers: the mail server the outbox sends to, and the agent's stand-in model, each only on this container.
    mail, mail_ports = helper(sys.executable, "tests/fakes/mail.py")
    model, model_port = helper(sys.executable, os.path.join(HERE, "model.py"))
    mail_login = f"smtp://sepia:mail-test-password@127.0.0.1:{mail_ports['smtp']}?security=none&from=billing%40unseen.example"
    mail_control = f"http://127.0.0.1:{mail_ports['http']}"
    store = os.environ["SEPIA_STORE"]
    passwords = {who: os.environ.get("SHOWCASE_PASSWORD") or secrets.token_urlsafe(12) for who, _, _ in (LENA, IDA, TOM)}

    say("\n1. People, the team that owns overdue invoices, and the agent's model, in Settings")
    made = subprocess.run(["sepia-engine", "actor", "add", MODEL, LENA[0], "--kind", "person", "--level", LENA[1], "--compartments", "finance"], capture_output=True, text=True)
    if made.returncode != 0:
        stop("The showcase has run on this install already. Run `docker compose down -v`, then this again, to start from nothing.")
    lena = Sepia(LENA[0], token=made.stdout.strip().splitlines()[-1])
    run("sepia-engine", "person", "password", MODEL, LENA[0], stdin=passwords[LENA[0]] + "\n")
    for who, level, _ in (IDA, TOM):
        lena.settle({"do": "add_person", "id": who, "level": level, "compartments": ["finance"], "password": passwords[who]})
    lena.settle({"do": "add_team", "id": "receivables", "name": "Receivables"})
    for who in ("ida", "tom"):
        lena.settle({"do": "add_member", "id": "receivables", "person": who})
    routed = lena.settle({"do": "set_routing", "rule": "Invoice.overdue", "owner_kind": "team", "owner": "receivables", "due_days": 14})
    say(f"   Overdue invoices go to the Receivables team, due in 14 days: {routed['assigned']} open ones assigned.")
    lena.settle({"do": "add_endpoint", "id": "stand-in", "url": f"http://127.0.0.1:{model_port['port']}/v1", "model": "stand-in", "runs": "inside", "highest_level": "confidential", "compartments": ["finance"]})
    lena.settle({"do": "set_price", "id": "stand-in", "input_per_million": 3, "output_per_million": 15})
    lena.settle({"do": "set_spend_cap", "currency": "EUR"})
    say("   The stand-in model is priced at EUR 3 a million tokens in and 15 out, so spend counts as a hosted model's would.")

    say("\n2. The agent, with its limits")
    agent = {
        "id": "chaser", "task": TASK, "level": "confidential", "compartments": ["finance"], "handles": ["Invoice.overdue"],
        "endpoint": "stand-in", "most_steps": 4, "most_runs_per_day": 25, "most_spend_per_month": 40,
        "holdout": {"share": 0.2, "measure": "Invoice.days_to_get_paid"},
    }
    created = lena.send("POST", "/api/agents", agent)
    if created.get("error"):
        stop(f"The agent couldn't be made: {created.get('message')}")
    say("   chaser handles Invoice.overdue, sends 25 reminders a day without a person, may spend EUR 40 a month, and leaves 20% alone.")

    ida, tom = Sepia(IDA[0], password=passwords["ida"]), Sepia(TOM[0], password=passwords["tom"])
    readers = ((ida, IDA[2]), (tom, TOM[2]))

    say("\n3. Before: what's overdue, and what the order system's own dunning reached")
    before = {}
    for person, label in readers:
        count, stake, read = at_stake(person)
        overdue, dunned, dread = overdue_with_dunning(person)
        before[person.who] = (count, stake)
        say(f"   {label}: {count} overdue invoices, {stake} at stake {read}")
        say(f"      {dunned} of {overdue} had ever had a reminder from the order system (its dunning level), which says how many, not when {dread}")

    say("\n4. The agent works through its list")
    started, rounds = time.time(), 0
    while True:
        report = last_json(run("sepia-engine", "agents", MODEL, "--once"))
        rounds += 1
        handled = report.get("handled", [])
        stopped = [h for h in handled if h.get("state") == "not_started"]
        if stopped:
            say(f"   It stopped: {stopped[0].get('problem')}")
            break
        if not handled:
            break
        if rounds % 10 == 0:
            say(f"   {rounds} rounds so far")
    say(f"   {rounds} rounds in {time.time() - started:.0f} s")

    say("\n5. Ida approves what waits for a person, in batches")
    approved, batches = 0, 0
    for _ in range(50):
        waiting = ida.call("batches", {})
        batch = next(iter(waiting.get("batches") or []), None)
        if not batch:
            break
        ids = [m["run"] for m in batch.get("members", [])]
        args = {"ids": ids, "decision": "approve", "batch": batch.get("key"), "note": "Checked the samples. Send them."}
        decided = ida.call("decide_batch", args)
        if not decided.get("decided"):
            stop(f"Ida's batch wasn't approved: {decided.get('message') or decided.get('each', [{}])[0].get('message')}")
        approved += decided["decided"]
        batches += 1
        say(f"   approved {decided['decided']} reminders, {money(batch.get('totals'))} {cite('decide_batch', {'batch': batch.get('key'), 'ids': f'{len(ids)} decisions'})}")
    # Fewer than three alike don't make a batch, so they're decided one at a time.
    for choice in ida.call("decisions", {"kind": "approve", "limit": 100}).get("choices", []):
        run_id = (choice.get("opens") or {}).get("run")
        if choice.get("kind") == "approve" and run_id:
            done = ida.call("decide", {"id": run_id, "decision": "approve"})
            approved += 0 if done.get("error") else 1
    say(f"   {approved} reminders approved, in {batches} batches")

    say("\n6. The outbox sends the reminders to the local mail server")
    for _ in range(50):
        sent = last_json(run("sepia-worker", "outbox", MODEL, "--store", store, "--once", "--python", sys.executable, env={"SEPIA_SOURCE_MAIL_DSN": mail_login}))
        if not (sent.get("outbox") or {}).get("sent"):
            break
    with urllib.request.urlopen(f"{mail_control}/_sent", timeout=30) as answer:
        say(f"   The mail server holds {len(json.load(answer))} reminders. None left this machine.")

    # What was at stake on each group as the reminders went: the rule's value, each invoice's outstanding amount.
    stakes = {person.who: chaser_of(person.call("value", {})) for person, _ in readers}

    say(f"\n7. Time moves on {DAYS} days, and the sample's customers pay")
    paid = last_json(run(sys.executable, os.path.join(HERE, "customers.py"), "--mail", mail_control, "--days", str(DAYS)))
    say(f"   {paid['paid_after_a_reminder']} of {paid['reminded']} reminded invoices paid, and {paid['paid_without_one']} of {paid['overdue'] - paid['reminded']} that weren't")
    say("   Sepia syncs the order system, which takes a few minutes")
    run("sepia-worker", "sync", MODEL, "--store", store, "--python", sys.executable)

    say("\n8. After, at each person's clearance, checked against answers.sql")
    ok = True
    for person, label in readers:
        say(f"   {label}:")
        value = person.call("value", {})
        measure = (value.get("measures") or [{}])[0]
        chaser = chaser_of(value)
        still = chaser_of(person.call("value", {"measure": "Invoice.overdue_count", "agent": "chaser"}))
        for part, name in (("worked", "reminded by the agent"), ("held_out", "left alone")):
            figure = chaser.get(part, {})
            say(f"      {name}: {figure.get('count')} invoices")
            say(f"         days to get paid: {days(figure.get('value'))} {cite('value', {'measure': 'Invoice.days_to_get_paid', 'agent': 'chaser'}, part)}")
            say(f"         still overdue: {still.get(part, {}).get('value')} {cite('value', {'measure': 'Invoice.overdue_count', 'agent': 'chaser'}, part)}")
            say(f"         at stake: {stake_of(stakes[person.who].get(part))} as the reminders went, and {stake_of(figure)} now {cite('value', {'measure': 'Invoice.days_to_get_paid', 'agent': 'chaser'}, part + '.at_stake')}")
        say(f"      the agent's effect on days to get paid: {chaser.get('effect')} {cite('value', {'measure': 'Invoice.days_to_get_paid', 'agent': 'chaser'}, 'effect')}")
        baseline = measure.get("baseline", {})
        b = baseline.get("before", {})
        say(f"      before Sepia, the invoices paid in the year to {baseline.get('sepia_since')}: {b.get('count')}, {days(b.get('value'))} {cite('value', {'measure': 'Invoice.days_to_get_paid'}, 'baseline.before')}")
        count, stake, read = at_stake(person)
        say(f"      overdue now: {count} invoices with {stake} at stake, from {before[person.who][0]} with {before[person.who][1]} {read}")
        ok = checked(person, chaser, baseline) and ok

    say("\n9. A person's part, and what the agent spent")
    decided = lena.call("decided", {"agent": "chaser", "limit": 1})
    # Decided counts who decided each: whatever no person decided went without one.
    by_person = {p.get("value"): p.get("count", 0) for p in (decided.get("filters") or {}).get("person", []) if isinstance(p, dict)}
    total = decided.get("total", 0)
    people = ", ".join(f"{count} by {who}" for who, count in by_person.items()) or "none"
    say(f"   chaser's {total} reminders: approved {people}, and {total - sum(by_person.values())} went without a person {cite('decided', {'agent': 'chaser'}, 'filters.person')}")
    say(f"   nobody wrote a reminder by hand: each one's text came from its invoice")
    spend = lena.send("GET", "/api/agents/chaser").get("spend") or {}
    say(f"   it spent {money(spend.get('this_month'))} of its {money(spend.get('most_per_month'))} cap this month [GET /api/agents/chaser spend]")

    say("\n10. A board of the measures that matter, shared with Tom")
    board = ida.send("POST", "/api/dashboards", {"title": "Order to cash"})
    widgets = [
        ("number", "Overdue invoices", {"tool": "metric", "args": {"name": "Invoice.overdue_count"}}),
        ("bars", "Overdue, by currency", {"tool": "metric", "args": {"name": "Invoice.overdue_total", "group_by": "currency"}}),
        ("bars", "Days to get paid, by segment", {"tool": "metric", "args": {"name": "Invoice.days_to_get_paid", "group_by": "customer.segment"}}),
        ("flags", "Open signals", {"tool": "flags", "args": {"counts": True}}),
        ("decisions", "Waiting for a decision", {"tool": "proposals", "args": {"state": "waiting"}}),
    ]
    for kind, title, source in widgets:
        pinned = ida.send("POST", "/api/dashboards/pin", {"dashboard": board.get("id"), "kind": kind, "title": title, "source": source})
        if pinned.get("error"):
            say(f"   `{title}` wasn't added: {pinned.get('message')}")
    shared = ida.call("share", {"board": board.get("id"), "person": "tom"})
    say(f"   Board {board.get('id')}, Order to cash{'' if shared.get('error') else ', shared with Tom'}")

    say("\nSign in at http://localhost:8080 (or your SEPIA_PORT) to see it:")
    for who, _, label in (LENA, IDA, TOM):
        say(f"   {who}: {passwords[who]}   {label}")
    say("Home shows the agent's groups, Decisions the receivables team's work, Analyse > Compare with the holdout, and Build > Agents the agent's limits.")
    say("The agent's model and the mail server stop with this, so nothing more is sent.")
    mail.stdin.close()
    model.stdin.close()
    if not ok:
        stop("Sepia's figures and answers.sql disagree. That's a bug: please report it with this output.")
    say("\nEvery figure matches the answer key.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
