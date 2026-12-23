"""The master data showcase on crm (SHOWCASE.md), from a fresh install to its measured result. It runs in Sepia's own
image, on the stack its compose.yaml starts:

    docker compose -f compose.yaml -f samples/crm/showcase/compose.yaml run --rm showcase

It sets up what a firm would in Settings and Agents, through Sepia's own API as the people who'd do it: a revenue
operations steward and a sales rep, the team that owns conflicts between sales and billing, an agent that proposes which
address wins where the two disagree and leaves a fifth of them alone, and one that gives billing sales' account number
where a firm has no golden record. Then the steward reviews the possible duplicates, Sepia syncs, the agents propose,
the steward approves, the outbox writes each fix to sales or billing, and Sepia syncs again. A board of the golden records
is made and shared, the two systems change again, and Sepia syncs once more. Every measure is printed with the read that
gives it again, at both people's clearances, and checked against `answers.py`, worked out from the two systems' own rows.

What stands in for what, so nothing leaves this machine:
- Sales and billing are the local servers in `tests/fakes/apis.py`, shaped like Salesforce and Stripe.
- The firms are `seed.py`'s story, and made up.
- The agents' model is `model.py`, which does the same with every piece of work. It isn't a model's judgement.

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

SEPIA = os.environ.get("SEPIA_URL", "http://127.0.0.1:8787")
MODEL = "data/model"
HERE = os.path.dirname(os.path.abspath(__file__))
SAMPLE = os.path.dirname(HERE)

# The people, at the clearances the story needs. Lena runs Sepia, and the agents work for her.
LENA = ("lena", "restricted", ["sales", "finance"], "Lena, who runs Sepia")
NORA = ("nora", "confidential", ["sales", "finance"], "Nora, revenue operations")
SAM = ("sam", "internal", ["sales"], "Sam, sales rep")

RECONCILER_TASK = (
    "Where sales and billing write to different addresses at a firm, propose the address that wins, as the actions' "
    "use_when says: sales', unless mail to it bounced, and then billing's. Don't write a note."
)
JOINER_TASK = (
    "Where a firm is one record in both systems but has no golden record, because billing doesn't hold sales' account "
    "number, propose giving billing that number. Don't write a note."
)
HOLDOUT = 0.2
# The two-letter codes billing keeps countries as, by the names sales writes, for the steward's review.
CODES = {"Germany": "DE", "United Kingdom": "GB", "United States": "US", "France": "FR", "Netherlands": "NL", "Sweden": "SE", "Norway": "NO"}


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
    """A command in Sepia's image, such as the worker. What it prints is returned, and it stops the showcase if it
    fails, saying only that, since what a sync prints can quote a source."""
    done = subprocess.run(command, input=stdin, capture_output=True, text=True)
    if done.returncode != 0:
        stop(f"`{' '.join(command[:2])}` failed, so the showcase stops. Its log is in `docker compose logs sepia`, or run the step again by hand.")
    return done.stdout


def last_json(text: str) -> dict:
    lines = [line for line in text.strip().splitlines() if line.startswith("{")]
    return json.loads(lines[-1]) if lines else {}


def wait_for_sepia():
    say("Waiting for Sepia, and for the sample's first sync, which take a minute or two on a fresh install.")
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


def sync(label: str):
    started = time.time()
    run("sepia-worker", "sync", MODEL, "--store", os.environ["SEPIA_STORE"], "--python", sys.executable)
    say(f"   Sepia synced {label}, in {time.time() - started:.0f} s")


def outbox_rounds() -> int:
    sent = 0
    for _ in range(100):
        report = last_json(run("sepia-worker", "outbox", MODEL, "--store", os.environ["SEPIA_STORE"], "--once", "--python", sys.executable)).get("outbox") or {}
        if not report.get("sent"):
            break
        sent += len(report["sent"])
    return sent


def agent_rounds(label: str) -> int:
    started, rounds, handled_all = time.time(), 0, 0
    while True:
        report = last_json(run("sepia-engine", "agents", MODEL, "--once"))
        handled = report.get("handled", [])
        stopped = [h for h in handled if h.get("state") == "not_started"]
        if stopped:
            stop(f"An agent stopped: {stopped[0].get('problem')}")
        if not handled:
            break
        rounds += 1
        handled_all += len(handled)
    say(f"   {label}: {handled_all} pieces of work in {rounds} rounds, {time.time() - started:.0f} s")
    return handled_all


def answers(level: str, reviewed: bool = False, agreeing: list[str] | None = None) -> dict:
    command = [sys.executable, os.path.join(SAMPLE, "answers.py"), "--reader", level]
    if reviewed:
        command.append("--reviewed")
    if agreeing:
        command += ["--agreeing", ",".join(agreeing)]
    return json.loads(run(*command))


def number(value):
    if isinstance(value, list):
        value = value[0] if value else None
    if isinstance(value, dict):
        value = value.get("amount", value.get("value"))
    try:
        return float(value)
    except (TypeError, ValueError):
        return None


def money(value) -> str:
    amount = number(value)
    return "not shown" if amount is None else f"USD {amount:,.2f}"


def cite(tool: str, args: dict, part: str | None = None) -> str:
    return f"[{tool} {json.dumps(args, separators=(',', ':'))}{' ' + part if part else ''}]"


def same(label: str, shown, key) -> bool:
    if isinstance(key, float) or isinstance(shown, float):
        ok = shown is not None and key is not None and abs(float(shown) - float(key)) < 0.01
    else:
        ok = shown == key
    say(f"      answer key, {label}: {key}: {'the same' if ok else f'NOT THE SAME as {shown}'}")
    return ok


def metric(person: Sepia, name: str, group_by: str | None = None) -> dict:
    return person.call("metric", {"name": name, **({"group_by": group_by} if group_by else {})})


def groups(read: dict) -> dict:
    return {g.get("group"): number(g.get("value")) for g in read.get("groups") or []}


def conflicts_of(person: Sepia) -> dict:
    counts = person.call("flags", {"type": "GoldenCustomer", "counts": True}).get("counts", [])
    return next((c for c in counts if c.get("rule") == "emails_disagree"), {"open": 0})


def unjoined_of(person: Sepia) -> int:
    counts = person.call("flags", {"type": "Customer", "counts": True}).get("counts", [])
    return next((c.get("open", 0) for c in counts if c.get("rule") == "not_joined"), 0)


def duplicates_waiting(person: Sepia) -> list[int]:
    choices = person.call("decisions", {"kind": "duplicate", "limit": 100}).get("choices", [])
    return [c["opens"]["duplicate"] for c in choices if (c.get("opens") or {}).get("duplicate")]


def figures(person: Sepia, label: str, key: dict, ok: bool) -> bool:
    """A reader's golden records, customers, coverage, conflicts and firms without a golden record, against the key."""
    say(f"   {label}:")
    golden = number(metric(person, "GoldenCustomer.golden_count").get("value"))
    say(f"      {golden:.0f} golden records {cite('metric', {'name': 'GoldenCustomer.golden_count'})}")
    ok = same("golden records", golden, float(key["golden"])) and ok
    customers = number(metric(person, "Customer.customer_count").get("value"))
    say(f"      {customers:.0f} customer records {cite('metric', {'name': 'Customer.customer_count'})}")
    ok = same("customer records", customers, float(key["customers"])) and ok
    coverage = number(metric(person, "Customer.golden_share").get("value"))
    say(f"      {coverage:.2f}% of them with one golden record {cite('metric', {'name': 'Customer.golden_share'})}")
    ok = same("coverage, %", round(coverage, 2), key["coverage"]) and ok
    conflicts = conflicts_of(person)
    say(f"      {conflicts.get('open', 0)} firms whose two systems write to different addresses, what they owe: {money(conflicts.get('value'))} {cite('flags', {'type': 'GoldenCustomer', 'counts': True})}")
    ok = same("conflicts", conflicts.get("open", 0), key["conflicts"]) and ok
    if key["at_stake"] is not None:
        ok = same("owed by them, USD", number(conflicts.get("value")), key["at_stake"]) and ok
    unjoined = unjoined_of(person)
    say(f"      {unjoined} firms that are one record in both systems with no golden record {cite('flags', {'type': 'Customer', 'counts': True})}")
    ok = same("firms with no golden record", unjoined, key["unjoined"]) and ok
    return ok


def check_board(person: Sepia, board: int, key: dict, ok: bool) -> bool:
    charts = person.send("GET", f"/api/dashboards/{board}").get("charts") or []
    by = lambda name, group=None: next((c for c in charts if (c.get("source") or {}).get("args", {}).get("name") == name and (c.get("source") or {}).get("args", {}).get("group_by") == group), None)  # noqa: E731
    golden = number(((by("GoldenCustomer.golden_count") or {}).get("result") or {}).get("value"))
    segments = groups((by("GoldenCustomer.golden_count", "segment") or {}).get("result") or {})
    coverage = number(((by("Customer.golden_share") or {}).get("result") or {}).get("value"))
    owed = by("GoldenCustomer.total_balance", "segment")
    withheld = sum(1 for c in charts if c.get("withheld"))
    say(f"      golden records {golden:.0f}, by segment {json.dumps({k: int(v) for k, v in segments.items()})}, coverage {coverage:.2f}%")
    ok = same("golden records", golden, float(key["golden"])) and ok
    ok = same("golden records by segment", {k: int(v) for k, v in segments.items()}, key["golden_by_segment"]) and ok
    ok = same("coverage, %", round(coverage, 2), key["coverage"]) and ok
    if key["balance_by_segment"] is not None:
        shown = {k: round(v, 2) for k, v in groups((owed or {}).get("result") or {}).items()}
        say(f"      what they owe, by segment: {json.dumps(shown)}")
        ok = same("what they owe, by segment, USD", shown, key["balance_by_segment"]) and ok
    else:
        say(f"      what they owe, by segment: {'withheld, since balances are above this reader' if owed is None and withheld == 1 else 'SHOWN to a reader not cleared for it'}")
        ok = ok and owed is None and withheld == 1
    return ok


def main() -> int:
    wait_for_sepia()
    started_with = open("data/sample").read().strip() if os.path.exists("data/sample") else None
    if started_with != "crm":
        stop("This install didn't start with crm. Run `docker compose down -v` with the showcase's files, then this again.")

    model = subprocess.Popen([sys.executable, os.path.join(HERE, "model.py")], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    model_port = json.loads(model.stdout.readline())["port"]
    passwords = {who: os.environ.get("SHOWCASE_PASSWORD") or secrets.token_urlsafe(12) for who, _, _, _ in (LENA, NORA, SAM)}

    say("\n1. People, the revenue operations team, routing, and the agents' model, in Settings")
    made = subprocess.run(["sepia-engine", "actor", "add", MODEL, LENA[0], "--kind", "person", "--level", LENA[1], "--compartments", ",".join(LENA[2])], capture_output=True, text=True)
    if made.returncode != 0:
        stop("The showcase has run on this install already. Run `docker compose down -v` with the showcase's files, then this again, to start from nothing.")
    lena = Sepia(LENA[0], token=made.stdout.strip().splitlines()[-1])
    run("sepia-engine", "person", "password", MODEL, LENA[0], stdin=passwords[LENA[0]] + "\n")
    for who, level, compartments, _ in (NORA, SAM):
        lena.settle({"do": "add_person", "id": who, "level": level, "compartments": compartments, "password": passwords[who]})
    lena.settle({"do": "add_team", "id": "revenue_ops", "name": "Revenue operations"})
    for who in ("nora", "sam"):
        lena.settle({"do": "add_member", "id": "revenue_ops", "person": who})
    for rule, kind, owner, due in (("GoldenCustomer.emails_disagree", "team", "revenue_ops", 5), ("Customer.not_joined", "person", "nora", 5)):
        routed = lena.settle({"do": "set_routing", "rule": rule, "owner_kind": kind, "owner": owner, "due_days": due})
        say(f"   {rule} goes to {owner}, due in {due} days: {routed.get('assigned')} open ones assigned")
    lena.settle({"do": "add_endpoint", "id": "stand-in", "url": f"http://127.0.0.1:{model_port}/v1", "model": "stand-in", "runs": "inside", "highest_level": "confidential", "compartments": ["sales"]})
    lena.settle({"do": "set_price", "id": "stand-in", "input_per_million": 3, "output_per_million": 15})
    lena.settle({"do": "set_spend_cap", "currency": "EUR"})
    say("   The stand-in model is priced at EUR 3 a million tokens in and 15 out, so spend counts as a hosted model's would.")

    say("\n2. The agents, with their limits")
    for agent in (
        {"id": "reconciler", "task": RECONCILER_TASK, "level": "confidential", "compartments": ["sales"], "handles": ["GoldenCustomer.emails_disagree"],
         "endpoint": "stand-in", "most_steps": 4, "most_runs_per_day": 50, "most_spend_per_month": 20, "holdout": {"share": HOLDOUT, "measure": "GoldenCustomer.agreeing_share"}},
        {"id": "joiner", "task": JOINER_TASK, "level": "confidential", "compartments": ["sales"], "handles": ["Customer.not_joined"],
         "endpoint": "stand-in", "most_steps": 3, "most_runs_per_day": 50, "most_spend_per_month": 20},
    ):
        created = lena.send("POST", "/api/agents", agent)
        if created.get("error"):
            stop(f"The agent {agent['id']} couldn't be made: {created.get('message')}")
    say(f"   reconciler proposes which address wins where sales and billing disagree, and leaves {HOLDOUT:.0%} of them alone, measured by GoldenCustomer.agreeing_share.")
    say("   joiner proposes giving billing sales' account number where a firm is one record in both systems with no golden record.")
    say("   Every write they propose waits for one person's approval: the model asks for it on each.")

    nora, sam = Sepia(NORA[0], password=passwords["nora"]), Sepia(SAM[0], password=passwords["sam"])
    readers = ((nora, "confidential", NORA[3]), (sam, "internal", SAM[3]))
    ok = True

    say("\n3. Before, checked against answers.py")
    before = {}
    for person, level, label in readers:
        key = answers(level)
        ok = figures(person, label, key, ok)
        waiting = duplicates_waiting(person)
        say(f"      {len(waiting)} possible duplicates waiting in Decisions {cite('decisions', {'kind': 'duplicate'})}")
        ok = same("pairs to review", len(waiting), len(key["to_merge"]) + len(key["to_reject"])) and ok
        before[person.who] = key

    say("\n4. Nora reviews the possible duplicates: one firm where both records hold the same country, two where they don't")
    review_started = time.time()
    merged = rejected = 0
    for duplicate in duplicates_waiting(nora):
        view = nora.call("duplicate", {"id": duplicate})
        country = next((r for r in view.get("compare") or [] if r.get("property") == "country"), {})
        a, b = (CODES.get(country.get(side), country.get(side)) for side in ("a", "b"))
        decision = "merge" if a == b else "reject"
        done = nora.call("decide_duplicate", {"id": duplicate, "decision": decision})
        if done.get("error"):
            stop(f"Nora's decision on a possible duplicate was refused: {done.get('message')}")
        merged, rejected = merged + (decision == "merge"), rejected + (decision == "reject")
        say(f"   {view.get('title')}: {' and '.join(r['title'] for r in view.get('records', []) if isinstance(r, dict)) or duplicate}, {'merged' if decision == 'merge' else 'two firms, rejected'}")
    key = before["nora"]
    say(f"   {merged} merged and {rejected} rejected, in {time.time() - review_started:.0f} s")
    ok = same("pairs that are one firm", merged, len(key["to_merge"])) and ok
    ok = same("pairs that are two firms", rejected, len(key["to_reject"])) and ok
    sync("so each merged firm takes its values from its rows")

    say("\n5. The agents work through their lists")
    agent_rounds("first pass")

    say("\n6. Nora approves what waits for her")
    approved = 0
    for _ in range(20):
        batch = next(iter(nora.call("batches", {}).get("batches") or []), None)
        if not batch:
            break
        ids = [m["run"] for m in batch.get("members", [])]
        decided = nora.call("decide_batch", {"ids": ids, "decision": "approve", "batch": batch.get("key"), "note": "Checked the samples."})
        if not decided.get("decided"):
            stop(f"Nora's batch wasn't approved: {decided.get('message')}")
        approved += decided["decided"]
        say(f"   Nora approved a batch of {decided['decided']}: {batch.get('title') or batch.get('key')} {cite('decide_batch', {'batch': batch.get('key'), 'ids': f'{len(ids)} decisions'})}")
    singles = 0
    for choice in nora.call("decisions", {"kind": "approve", "limit": 100}).get("choices", []):
        run_id = (choice.get("opens") or {}).get("run")
        if run_id and not nora.call("decide", {"id": run_id, "decision": "approve"}).get("error"):
            singles += 1
    if singles:
        say(f"   and {singles} more one at a time")
    approved += singles

    say("\n7. The outbox writes each fix to sales or billing, and Sepia syncs")
    sent = outbox_rounds()
    say(f"   The outbox made {sent} writes to the two systems, each once, each on the record it fixes {cite('decided', {'agent': 'reconciler'})} {cite('decided', {'agent': 'joiner'})}")
    sync("again")

    say("\n8. After, at each person's clearance, checked against answers.py")
    for person, level, label in readers:
        key = answers(level, reviewed=True)
        ok = figures(person, label, key, ok)
        value = person.call("value", {})
        measure = next((m for m in value.get("measures") or [] if m.get("measure") == "GoldenCustomer.agreeing_share"), {})
        agent = next((a for a in measure.get("agents") or [] if a.get("agent") == "reconciler"), {})
        for part, name in (("worked", "worked by the agent"), ("held_out", "left alone")):
            figure = agent.get(part) or {}
            numbers = [i.rsplit(":", 1)[-1] for i in figure.get("ids") or []]
            say(f"      conflicts {name}: {figure.get('count')}, {number(figure.get('value')) or 0:.0f}% of them now with one address {cite('value', {'measure': 'GoldenCustomer.agreeing_share', 'agent': 'reconciler'}, part)}")
            ok = same(f"{part.replace('_', ' ')}, agreeing, %", round(number(figure.get("value")) or 0, 2), answers(level, True, numbers)["agreeing"]) and ok
        say(f"      the agent's effect: {agent.get('effect')} points {cite('value', {'measure': 'GoldenCustomer.agreeing_share', 'agent': 'reconciler'}, 'effect')}")

    say("\n9. A board of the golden records, made by Nora and shared with Sam")
    board = nora.send("POST", "/api/dashboards", {"title": "Customer master data"})
    for kind, title, source in (
        ("number", "Golden records", {"tool": "metric", "args": {"name": "GoldenCustomer.golden_count"}}),
        ("bars", "Golden records by segment", {"tool": "metric", "args": {"name": "GoldenCustomer.golden_count", "group_by": "segment"}}),
        ("bars", "What they owe, by segment", {"tool": "metric", "args": {"name": "GoldenCustomer.total_balance", "group_by": "segment"}}),
        ("number", "Customers with one golden record, %", {"tool": "metric", "args": {"name": "Customer.golden_share"}}),
        ("flags", "Open signals", {"tool": "flags", "args": {"counts": True}}),
        ("decisions", "Waiting for a decision", {"tool": "proposals", "args": {"state": "waiting"}}),
    ):
        pinned = nora.send("POST", "/api/dashboards/pin", {"dashboard": board.get("id"), "kind": kind, "title": title, "source": source})
        if pinned.get("error"):
            say(f"   `{title}` wasn't added: {pinned.get('message')}")
    shared = nora.call("share", {"board": board.get("id"), "person": "sam"})
    say(f"   Board {board.get('id')}, Customer master data{'' if shared.get('error') else ', shared with Sam'} [GET /api/dashboards/{board.get('id')}]")
    for person, level, label in readers:
        say(f"   {label} reads it:")
        ok = check_board(person, board["id"], answers(level, reviewed=True), ok)

    say("\n10. The systems change: payments come in, firms move segment in sales, a new firm signs, and billing corrects an address by hand")
    run(sys.executable, os.path.join(SAMPLE, "seed.py"), "later")
    sync("with what changed")
    for person, level, label in readers:
        key = answers(level, reviewed=True)
        say(f"   {label} reads the board again:")
        ok = check_board(person, board["id"], key, ok)
        conflicts = conflicts_of(person)
        say(f"      firms whose systems disagree: {conflicts.get('open', 0)}")
        ok = same("conflicts", conflicts.get("open", 0), key["conflicts"]) and ok

    say("\n11. A person's part, and what the agents spent")
    for agent in ("reconciler", "joiner"):
        decided = lena.call("decided", {"agent": agent, "limit": 1})
        by_person = {p.get("value"): p.get("count", 0) for p in (decided.get("filters") or {}).get("person", []) if isinstance(p, dict)}
        total = decided.get("matching", 0)
        people = ", ".join(f"{count} by {who}" for who, count in by_person.items()) or "none"
        say(f"   {agent}'s {total} actions: approved {people}, and {total - sum(by_person.values())} went without a person {cite('decided', {'agent': agent}, 'filters.person')}")
        spend = lena.send("GET", f"/api/agents/{agent}").get("spend") or {}
        spent = spend.get("this_month")
        say(f"   {agent} spent {'EUR ' + format(number(spent), ',.2f') if number(spent) is not None else 'nothing'} of its EUR 20 cap this month [GET /api/agents/{agent} spend]")
    say(f"   Nora made {merged + rejected} decisions on possible duplicates and approved {approved} writes. Nobody typed an address or a number into either system.")

    say("\nSign in at http://localhost:8080 (or your SEPIA_PORT) to see it:")
    for who, _, _, label in (LENA, NORA, SAM):
        say(f"   {who}: {passwords[who]}   {label}")
    say("Decisions shows the conflicts and what was decided, a golden record where each value came from, Analyse the Customer master data board, and Build > Agents the agents' limits.")
    model.stdin.close()
    if not ok:
        stop("Sepia's figures and answers.py disagree. That's a bug: please report it with this output.")
    say("\nEvery figure matches the answer key.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
