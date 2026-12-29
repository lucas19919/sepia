#!/usr/bin/env python3
"""Sepia's reference training server.

Implements the pluggable runner HTTP API expected by `crates/engine/src/studio.rs`:
- `POST /jobs`              — accepts `{ base_model, method: "lora" | "dpo", dataset, dataset_hash, params }`,
                              runs LoRA / DPO fine-tuning (Unsloth/TRL when installed, or deterministic
                              dry-run mode when `SEPIA_RUNNER_DRY_RUN=1`), and saves the adapter artifact.
- `GET  /jobs/{id}`         — returns `{ id, state, progress, error }`
- `GET  /jobs/{id}/artifact`— returns `{ artifact, path, sha256 }`
- `POST /serve`             — registers/activates the LoRA adapter on a multi-LoRA OpenAI-compatible
                              vLLM server (or returns the configured `SEPIA_VLLM_URL` + adapter name).

Security:
- Every request needs the bearer token in `SEPIA_RUNNER_TOKEN`. Without one it starts only on 127.0.0.1.
- Never reaches back into Sepia; datasets arrive inline in `POST /jobs`.
- Never logs raw dataset rows or API keys.
"""

from __future__ import annotations

import hashlib
import hmac
import json
import os
import subprocess
import sys
import threading
import time
import uuid
from dataclasses import dataclass, field
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any


# This machine alone, which is where the runner listens unless `SEPIA_RUNNER_HOST` says otherwise.
HERE = "127.0.0.1"


@dataclass
class RunnerConfig:
    host: str = HERE
    port: int = 8090
    work_dir: Path = Path("/var/lib/sepia-runner")
    vllm_url: str = "http://127.0.0.1:8000/v1"
    token: str = ""
    dry_run: bool = False


@dataclass
class JobState:
    id: str
    base_model: str
    method: str
    dataset_hash: str
    params: dict[str, Any]
    state: str = "queued"
    progress: float = 0.0
    artifact: str | None = None
    artifact_path: Path | None = None
    error: str | None = None
    created_at: float = field(default_factory=time.time)


class RunnerEngine:
    def __init__(self, config: RunnerConfig) -> None:
        self.config = config
        self.config.work_dir.mkdir(parents=True, exist_ok=True)
        self._lock = threading.Lock()
        self._jobs: dict[str, JobState] = {}
        self._served: dict[str, dict[str, str]] = {}

    def submit(self, payload: dict[str, Any]) -> dict[str, Any]:
        base_model = str(payload.get("base_model") or "").strip()
        method = str(payload.get("method") or "lora").strip().lower()
        dataset = str(payload.get("dataset") or "")
        dataset_hash = str(payload.get("dataset_hash") or hashlib.sha256(dataset.encode("utf-8")).hexdigest())
        params = payload.get("params") if isinstance(payload.get("params"), dict) else {}

        if not base_model:
            raise ValueError("base_model is required")
        if method not in ("lora", "dpo"):
            raise ValueError("method must be 'lora' or 'dpo'")
        if not dataset.strip():
            raise ValueError("dataset must not be empty")

        job_id = f"job-{uuid.uuid4().hex[:12]}"
        job_dir = self.config.work_dir / job_id
        job_dir.mkdir(parents=True, exist_ok=True)
        dataset_path = job_dir / ("dpo.jsonl" if method == "dpo" else "train.jsonl")
        dataset_path.write_text(dataset, encoding="utf-8")

        job = JobState(
            id=job_id,
            base_model=base_model,
            method=method,
            dataset_hash=dataset_hash,
            params=params,
            state="queued",
            progress=0.0,
        )
        with self._lock:
            self._jobs[job_id] = job

        worker = threading.Thread(target=self._run_job, args=(job_id, dataset_path, job_dir), daemon=True)
        worker.start()
        return {"id": job.id, "state": job.state, "progress": job.progress}

    def _run_job(self, job_id: str, dataset_path: Path, job_dir: Path) -> None:
        with self._lock:
            job = self._jobs[job_id]
            job.state = "training"
            job.progress = 0.1

        adapter_dir = job_dir / "adapter"
        adapter_dir.mkdir(parents=True, exist_ok=True)
        artifact_name = f"sepia-{job.method}-{job.dataset_hash[:8]}-{job_id[-6:]}"

        try:
            if self.config.dry_run:
                # Deterministic dry-run artifact for CI / smoke checks without a GPU.
                lines = [ln for ln in dataset_path.read_text(encoding="utf-8").splitlines() if ln.strip()]
                manifest = {
                    "artifact": artifact_name,
                    "base_model": job.base_model,
                    "method": job.method,
                    "dataset_hash": job.dataset_hash,
                    "examples": len(lines),
                    "dry_run": True,
                }
                (adapter_dir / "adapter_config.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
                with self._lock:
                    job.progress = 1.0
                    job.state = "done"
                    job.artifact = artifact_name
                    job.artifact_path = adapter_dir
                return

            # Real GPU training path via Unsloth/TRL trainer script.
            trainer = Path(__file__).with_name("train_adapter.py")
            cmd = [
                sys.executable,
                str(trainer),
                "--base-model",
                job.base_model,
                "--method",
                job.method,
                "--dataset",
                str(dataset_path),
                "--out",
                str(adapter_dir),
                "--params",
                json.dumps(job.params),
            ]
            proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
            if proc.returncode != 0:
                err_tail = (proc.stderr or proc.stdout or "trainer exited with non-zero status").strip()[-500:]
                raise RuntimeError(err_tail)

            with self._lock:
                job.progress = 1.0
                job.state = "done"
                job.artifact = artifact_name
                job.artifact_path = adapter_dir
        except Exception as exc:  # noqa: BLE001
            with self._lock:
                job.state = "failed"
                job.error = str(exc)[:400]

    def get_job(self, job_id: str) -> dict[str, Any] | None:
        with self._lock:
            job = self._jobs.get(job_id)
            if not job:
                return None
            return {
                "id": job.id,
                "state": job.state,
                "progress": job.progress,
                "artifact": job.artifact,
                "error": job.error,
            }

    def get_artifact(self, job_id: str) -> dict[str, Any] | None:
        with self._lock:
            job = self._jobs.get(job_id)
            if not job or job.state != "done" or not job.artifact or not job.artifact_path:
                return None
            cfg = job.artifact_path / "adapter_config.json"
            digest = hashlib.sha256(cfg.read_bytes()).hexdigest() if cfg.is_file() else job.dataset_hash
            return {
                "artifact": job.artifact,
                "path": str(job.artifact_path),
                "sha256": digest,
            }

    def serve(self, payload: dict[str, Any]) -> dict[str, Any]:
        artifact = str(payload.get("artifact") or "").strip()
        if not artifact:
            raise ValueError("artifact is required")
        # In multi-LoRA vLLM deployments, each adapter is exposed by its adapter name on the shared vLLM endpoint.
        served = {
            "url": self.config.vllm_url.rstrip("/"),
            "model": artifact,
            "status": "serving",
        }
        with self._lock:
            self._served[artifact] = served
        return served


def make_handler(engine: RunnerEngine) -> type[BaseHTTPRequestHandler]:
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format: str, *args: Any) -> None:  # noqa: A002
            # Never log request bodies or headers that may carry secrets/datasets.
            sys.stderr.write(f"sepia-runner: {self.command} {self.path}\n")

        def _authorized(self) -> bool:
            expected = engine.config.token
            if not expected:
                return True
            got = self.headers.get("Authorization", "")
            prefix = "Bearer "
            if not got.startswith(prefix):
                return False
            return hmac.compare_digest(got[len(prefix) :].strip(), expected)

        def _send_json(self, code: int, body: dict[str, Any]) -> None:
            raw = json.dumps(body).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def _read_json(self) -> dict[str, Any]:
            length = int(self.headers.get("Content-Length") or "0")
            if length > 200 * 1024 * 1024:
                raise ValueError("payload too large")
            raw = self.rfile.read(length) if length > 0 else b"{}"
            parsed = json.loads(raw.decode("utf-8"))
            if not isinstance(parsed, dict):
                raise ValueError("JSON body must be an object")
            return parsed

        def do_GET(self) -> None:  # noqa: N802
            if not self._authorized():
                return self._send_json(401, {"error": "unauthorized"})
            if self.path == "/health":
                return self._send_json(200, {"ok": True, "dry_run": engine.config.dry_run})
            if self.path.startswith("/jobs/") and self.path.endswith("/artifact"):
                job_id = self.path[len("/jobs/") : -len("/artifact")].strip("/")
                art = engine.get_artifact(job_id)
                return self._send_json(200, art) if art else self._send_json(404, {"error": "not_ready"})
            if self.path.startswith("/jobs/"):
                job_id = self.path[len("/jobs/") :].strip("/")
                job = engine.get_job(job_id)
                return self._send_json(200, job) if job else self._send_json(404, {"error": "not_found"})
            return self._send_json(404, {"error": "not_found"})

        def do_POST(self) -> None:  # noqa: N802
            if not self._authorized():
                return self._send_json(401, {"error": "unauthorized"})
            try:
                body = self._read_json()
                if self.path == "/jobs":
                    return self._send_json(200, engine.submit(body))
                if self.path == "/serve":
                    return self._send_json(200, engine.serve(body))
                return self._send_json(404, {"error": "not_found"})
            except ValueError as exc:
                return self._send_json(400, {"error": "bad_request", "message": str(exc)})

    return Handler


def refusal(cfg: RunnerConfig) -> str | None:
    """Why the runner won't start as it's set up, or None. Without a token, whoever reaches it can train on the GPU and
    read what was trained, so then it has to be reachable from this machine only."""
    if cfg.token or cfg.host == HERE:
        return None
    return (
        f"SEPIA_RUNNER_TOKEN isn't set, and the runner would listen on {cfg.host}, where others can reach it. "
        f"Set SEPIA_RUNNER_TOKEN to a long random secret, or SEPIA_RUNNER_HOST to {HERE}"
    )


def main() -> int:
    cfg = RunnerConfig(
        host=os.environ.get("SEPIA_RUNNER_HOST", "").strip() or HERE,
        port=int(os.environ.get("SEPIA_RUNNER_PORT", "8090")),
        work_dir=Path(os.environ.get("SEPIA_RUNNER_WORK_DIR", "/var/lib/sepia-runner")),
        vllm_url=os.environ.get("SEPIA_VLLM_URL", "http://127.0.0.1:8000/v1"),
        token=os.environ.get("SEPIA_RUNNER_TOKEN", "").strip(),
        dry_run=os.environ.get("SEPIA_RUNNER_DRY_RUN", "").lower() in ("1", "true", "yes"),
    )
    if why := refusal(cfg):
        sys.stderr.write(f"sepia-runner: won't start: {why}\n")
        return 2
    engine = RunnerEngine(cfg)
    server = ThreadingHTTPServer((cfg.host, cfg.port), make_handler(engine))
    sys.stderr.write(f"sepia-runner: listening on http://{cfg.host}:{cfg.port} (dry_run={cfg.dry_run})\n")
    server.serve_forever()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
