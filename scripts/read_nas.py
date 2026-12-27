"""Measures how well Sepia reads and sorts a messy file server, against `scripts/messy_nas.py`'s answers.

`py -3 scripts/read_nas.py OUT` reads every file in `OUT/files` as a sync does, with the models on this machine and no
other, and prints what it got. What it read is kept in `OUT/read.jsonl`, so measuring again takes a few seconds; `--again`
reads from the start, and `--labels` opens the files again but keeps what was read on scans. Set SEPIA_MODELS, and build the reader first: `cargo build -p sepia-engine --example read_folder`.
"""

import collections
import hashlib
import json
import math
import os
import random
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "connectors"))
from sepia_connectors import documents, scans  # noqa: E402

READER = Path("target/debug/examples") / ("read_folder.exe" if os.name == "nt" else "read_folder")
PAPER = {"supplier_invoice": "Invoice", "own_invoice": "Invoice", "quote": "Quote", "order_confirmation": "OrderConfirmation", "delivery_note": "DeliveryNote", "contract": "Contract"}


def read(out, answers):
    """Every file's text, labels and vector, by its path."""
    given, taken = out / "to_read.jsonl", out / "read.jsonl"
    started, refused = time.time(), {}
    with given.open("w", encoding="utf-8") as to:
        for n, a in enumerate(answers):
            file = out / "files" / a["path"]
            try:
                said = documents.extract_file(file)
            except Exception as no:  # noqa: BLE001
                refused[a["path"]] = str(no)
                continue
            drawn = scans.draw(file, out / "pages" / str(n), said["scans"][:5])["pages"] if said["scans"] else []
            to.write(json.dumps({"path": a["path"], "chunks": said["chunks"], "pictures": [{"page": p["page"], "file": str(out / "pages" / str(n) / p["file"])} for p in drawn]}, ensure_ascii=False) + "\n")
    (out / "refused.json").write_text(json.dumps(refused, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"opened in {time.time() - started:.0f} s")
    started = time.time()
    subprocess.run([str(READER), str(given), str(taken)], check=True)
    print(f"read in {time.time() - started:.0f} s")


# Words: how much each says of a file, as the share of its words, and more the fewer files have it.
def words_of(text):
    return [w for w in re.findall(r"[^\W\d_]{3,}", text.lower())]


def weigh(texts):
    counts = [collections.Counter(words_of(t)) for t in texts]
    files = collections.Counter(w for c in counts for w in c)
    out = []
    for c in counts:
        v = {w: (1 + math.log(n)) * math.log((1 + len(texts)) / (1 + files[w])) for w, n in c.items() if files[w] > 1}
        size = math.sqrt(sum(x * x for x in v.values())) or 1
        out.append({w: x / size for w, x in v.items()})
    return out


def near_words(a, b):
    if len(a) > len(b):
        a, b = b, a
    return sum(x * b[w] for w, x in a.items() if w in b)


def group(n, near, least):
    """Files put together bottom up, by the average of how near they are, until no two groups are `least` near."""
    groups = {i: [i] for i in range(n)}
    sums = {(i, j): near[i][j] for i in range(n) for j in range(i)}
    get = lambda i, j: sums[(i, j) if i > j else (j, i)]  # noqa: E731
    best = {i: max(((get(i, j) / 1, j) for j in groups if j != i), default=(-1, -1)) for i in groups}
    while len(groups) > 1:
        i = max(groups, key=lambda g: best[g][0])
        score, j = best[i]
        if score < least:
            break
        for k in groups:
            if k not in (i, j):
                sums[(i, k) if i > k else (k, i)] = get(i, k) + get(j, k)
        groups[i] += groups.pop(j)
        best.pop(j)
        for k in groups:
            if k == i or best[k][1] in (i, j):
                best[k] = max(((get(k, o) / (len(groups[k]) * len(groups[o])), o) for o in groups if o != k), default=(-1, -1))
            else:
                now = get(k, i) / (len(groups[k]) * len(groups[i]))
                if now > best[k][0]:
                    best[k] = (now, i)
    return list(groups.values())


def share(a, b):
    return f"{a} of {b} ({100 * a / b:.0f}%)" if b else "none"


def label(out):
    """The values again: every file is opened again, but what was read on its scans and its vector are kept."""
    given, taken = out / "to_label.jsonl", out / "read.jsonl"
    with given.open("w", encoding="utf-8") as to:
        for r in map(json.loads, taken.read_text(encoding="utf-8").splitlines()):
            said = {"text": r["text"]} if r["scan_ms"] else {"chunks": documents.extract_file(out / "files" / r["path"])["chunks"]}
            to.write(json.dumps({"path": r["path"], "vector": r["vector"], "scan_ms": r["scan_ms"], **said}, ensure_ascii=False) + "\n")
    subprocess.run([str(READER), str(given), str(taken)], check=True)


def main(out, again, labels):
    answers = json.loads((out / "answers.json").read_text(encoding="utf-8"))
    if again or not (out / "read.jsonl").exists():
        read(out, answers)
    elif labels:
        label(out)
    got = {r["path"]: r for r in map(json.loads, (out / "read.jsonl").read_text(encoding="utf-8").splitlines())}

    print("\n1. Opening")
    paper = [a for a in answers if a["reads"] in ("text", "scan")]
    for how in ("text", "scan"):
        some = [a for a in paper if a["reads"] == how]
        print(f"   {how}: read", share(sum(len(words_of(got.get(a["path"], {}).get("text", ""))) >= 5 for a in some), len(some)))
    ms = [r["scan_ms"] for r in got.values() if r["scan_ms"]]
    print(f"   a scan takes {sorted(ms)[len(ms) // 2] / 1000:.1f} s, {sum(ms) / 1000:.0f} s for {len(ms)}")
    none = [a for a in answers if a["reads"] == "none"]
    print("   nothing to read, rightly:", share(sum(not got.get(a["path"], {}).get("text", "").strip() for a in none), len(none)))

    # One of each: copies of a file with the same bytes are found by their fingerprint, so they don't count again.
    prints, copies = {}, 0
    for a in answers:
        mark = hashlib.sha256((out / "files" / a["path"]).read_bytes()).hexdigest()
        copies += mark in prints and a["reads"] != "none"
        prints.setdefault(mark, a["path"])
    once = set(prints.values())
    docs = [a for a in paper if a["path"] in once and got.get(a["path"], {}).get("text", "").strip()]
    texts = [got[a["path"]]["text"] for a in docs]
    kinds = [a["kind"] for a in docs]
    print(f"\n2. Copies: {copies} found by fingerprint, of {sum('same_as' in a for a in answers)}. {len(docs)} files left to sort")

    vectors, words = [got[a["path"]]["vector"] for a in docs], weigh(texts)
    both = [[0.0] * len(docs) for _ in docs]
    means = [[0.0] * len(docs) for _ in docs]
    by_words = [[0.0] * len(docs) for _ in docs]
    lengths = [math.sqrt(math.sumprod(v, v)) for v in vectors]
    for i in range(len(docs)):
        for j in range(i):
            by_words[i][j] = by_words[j][i] = near_words(words[i], words[j])
            means[i][j] = means[j][i] = math.sumprod(vectors[i], vectors[j]) / (lengths[i] * lengths[j])
            both[i][j] = both[j][i] = (by_words[i][j] + max(0.0, means[i][j])) / 2

    print("\n3. What kind it is, from the words Sepia knows today (the file's name, then its heading)")
    known = [(a, got[a["path"]]) for a in docs if a["kind"] in PAPER]
    guess = lambda r: (r["named"] or [h[0] for h in sorted(r["headed"], key=lambda h: h[1])] or [None])[0]  # noqa: E731
    print("   the five kinds it's told:", share(sum(guess(r) == PAPER[a["kind"]] for a, r in known), len(known)), "right,", share(sum(guess(r) not in (None, PAPER[a["kind"]]) for a, r in known), len(known)), "wrong")
    others = [(a, got[a["path"]]) for a in docs if a["kind"] not in PAPER]
    print("   any other kind, taken for one of the five:", share(sum(guess(r) is not None for _, r in others), len(others)))

    print("\n4. Groups Sepia finds on its own, before anybody says what there is")
    for name, near, leasts in (("words", by_words, (0.10, 0.15, 0.20)), ("meaning", means, (0.5, 0.6, 0.7)), ("both", both, (0.30, 0.35, 0.40))):
        for least in leasts:
            groups = group(len(docs), near, least)
            large = [g for g in groups if len(g) >= 4]
            pure = sum(collections.Counter(kinds[i] for i in g).most_common(1)[0][1] for g in groups)
            found = {collections.Counter(kinds[i] for i in g).most_common(1)[0][0] for g in large}
            print(f"   {name} {least}: {len(large)} groups of 4 or more, holding {share(sum(map(len, large)), len(docs))}; {pure / len(docs):.0%} beside their own kind; {len(found)} of {len(set(kinds))} kinds have one")

    print("\n5. The rest, once a person has said what a few of each kind are (average of 20 draws)")
    draws = random.Random(1)
    for name, near in (("words", by_words), ("meaning", means), ("both", both)):
        line = []
        for each in (1, 3, 5, 10):
            right = total = sure = sure_right = 0
            for _ in range(20):
                shown = {k: draws.sample([i for i, kind in enumerate(kinds) if kind == k], min(each, kinds.count(k) - 1)) for k in set(kinds)}
                told = {i for some in shown.values() for i in some}
                for i in range(len(docs)):
                    if i in told:
                        continue
                    scores = sorted(((sum(sorted((near[i][j] for j in some), reverse=True)[:3]) / min(3, len(some)), k) for k, some in shown.items()), reverse=True)
                    total += 1
                    right += scores[0][1] == kinds[i]
                    if scores[0][0] >= 1.25 * max(scores[1][0], 0.01):
                        sure += 1
                        sure_right += scores[0][1] == kinds[i]
            line.append(f"{each}: {right / total:.0%} (sure of {sure / total:.0%}, {sure_right / max(1, sure):.1%} right)")
        print(f"   {name}  " + "   ".join(line))

    print("\n6. Values, where Sepia knows the kind")
    for how in ("text", "scan"):
        for field, truth in (("number", "number"), ("issued_on", "day"), ("total", "total")):
            right = wrong = missing = 0
            for a in docs:
                if a["reads"] != how or a["kind"] not in PAPER or truth not in a or (field == "issued_on" and a["kind"] == "contract"):
                    continue
                took = got[a["path"]]["fills"][PAPER[a["kind"]]].get(field)
                value = took and took[1]
                if value is None:
                    missing += 1
                    continue
                want = a[truth]
                if field == "total":
                    ok = isinstance(value, dict) and round(float(value.get("amount", 0)) * 100) == want
                else:
                    ok = str(value).strip() == str(want)
                right, wrong = right + ok, wrong + (not ok)
            print(f"   {how} {field}: right {share(right, right + wrong + missing)}, wrong {wrong}, not found {missing}")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("Usage: py -3 scripts/read_nas.py OUT [--again | --labels]")
    main(Path(sys.argv[1]).resolve(), "--again" in sys.argv, "--labels" in sys.argv)
