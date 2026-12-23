#!/usr/bin/env python3
"""Fine-Tune Studio Phase 1 offline study harness.

Evaluates one or more Sepia model endpoints against the live ontology's declared test questions
via `POST /api/evals`, compares untuned vs. fine-tuned pass rates, grounding, expected tool usage,
and wall-clock latency, and writes a Markdown + JSON comparison report.

Example:
    python tests/agent/fine_tune_study.py \
        --base-url http://127.0.0.1:8787 \
        --token "$SEPIA_TOKEN" \
        --endpoints frontier,local-8b,local-8b-lora \
        --limit 20 \
        --out study-results
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any


def post_json(url: str, token: str, payload: dict[str, Any], timeout: int = 600) -> dict[str, Any]:
    data = json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=data,
        method="POST",
        headers={
            "Content-Type": "application/json",
            "Authorization": f"Bearer {token}",
        },
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return json.loads(resp.read().decode("utf-8"))
    except urllib.error.HTTPError as exc:
        body = exc.read().decode("utf-8", errors="replace")
        raise RuntimeError(f"HTTP {exc.code} from {url}: {body}") from exc


def summarize_endpoint(endpoint: str, result: dict[str, Any], elapsed_s: float) -> dict[str, Any]:
    cases = result.get("cases") or []
    total = int(result.get("total") or len(cases))
    passed = int(result.get("passed") or 0)
    grounded = sum(1 for c in cases if c.get("grounded"))
    used_expected = sum(1 for c in cases if c.get("used_expected"))
    return {
        "endpoint": endpoint,
        "model": result.get("model") or endpoint,
        "model_version": result.get("model_version") or "",
        "total": total,
        "passed": passed,
        "pass_rate": float(result.get("pass_rate") or 0.0),
        "grounded_rate": (grounded / total) if total else 0.0,
        "tool_rate": (used_expected / total) if total else 0.0,
        "ok": bool(result.get("ok")),
        "elapsed_s": round(elapsed_s, 2),
        "cases": cases,
    }


def render_markdown(rows: list[dict[str, Any]], baseline_name: str | None) -> str:
    baseline = next((r for r in rows if r["endpoint"] == baseline_name), rows[0] if rows else None)
    lines = [
        "# Fine-Tune Studio Phase 1 — Eval Study",
        "",
        "| Endpoint | Model | Pass rate | Grounded | Expected tools | Passed | Time (s) | Delta vs baseline |",
        "|---|---|---:|---:|---:|---:|---:|---:|",
    ]
    for r in rows:
        delta = ""
        if baseline and r["endpoint"] != baseline["endpoint"]:
            diff = (r["pass_rate"] - baseline["pass_rate"]) * 100.0
            delta = f"{diff:+.1f} pp"
        elif baseline and r["endpoint"] == baseline["endpoint"]:
            delta = "baseline"
        lines.append(
            f"| `{r['endpoint']}` | `{r['model']}` | {r['pass_rate'] * 100:.1f}% | "
            f"{r['grounded_rate'] * 100:.1f}% | {r['tool_rate'] * 100:.1f}% | "
            f"{r['passed']}/{r['total']} | {r['elapsed_s']:.1f} | {delta} |"
        )
    lines.append("")
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Run Fine-Tune Studio Phase 1 eval comparison across endpoints.")
    parser.add_argument("--base-url", default=os.environ.get("SEPIA_URL", "http://127.0.0.1:8787"))
    parser.add_argument("--token", default=os.environ.get("SEPIA_TOKEN", ""))
    parser.add_argument("--endpoints", required=True, help="Comma-separated Sepia endpoint names to evaluate")
    parser.add_argument("--baseline", default=None, help="Endpoint name used as baseline for delta column")
    parser.add_argument("--type", dest="object_type", default=None, help="Optional ontology object type filter")
    parser.add_argument("--limit", type=int, default=20, help="Max ontology test cases per endpoint (1-50)")
    parser.add_argument("--min-pass-rate", type=float, default=0.8)
    parser.add_argument("--out", default="study-results", help="Output directory for report.md and report.json")
    args = parser.parse_args(argv)

    if not args.token:
        print("Set --token or SEPIA_TOKEN to a cleared person's token.", file=sys.stderr)
        return 2

    endpoints = [e.strip() for e in args.endpoints.split(",") if e.strip()]
    if not endpoints:
        print("Give at least one endpoint name in --endpoints.", file=sys.stderr)
        return 2

    url = args.base_url.rstrip("/") + "/api/evals"
    rows: list[dict[str, Any]] = []
    for ep in endpoints:
        body: dict[str, Any] = {
            "endpoint": ep,
            "limit": args.limit,
            "min_pass_rate": args.min_pass_rate,
        }
        if args.object_type:
            body["type"] = args.object_type
        t0 = time.monotonic()
        res = post_json(url, args.token, body)
        elapsed = time.monotonic() - t0
        if "error" in res:
            print(f"Eval refused for {ep}: {res['error']} — {res.get('message', '')}", file=sys.stderr)
            return 1
        rows.append(summarize_endpoint(ep, res, elapsed))

    out_dir = Path(args.out)
    out_dir.mkdir(parents=True, exist_ok=True)
    md = render_markdown(rows, args.baseline)
    (out_dir / "report.md").write_text(md, encoding="utf-8")
    (out_dir / "report.json").write_text(json.dumps({"results": rows}, indent=2) + "\n", encoding="utf-8")
    print(md)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
