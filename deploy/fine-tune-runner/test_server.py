import contextlib
import io
import json
import os
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
import server as runner_server  # noqa: E402


class ReferenceRunnerTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        cfg = runner_server.RunnerConfig(
            host="127.0.0.1",
            port=0,
            work_dir=Path(self.tmp.name),
            vllm_url="http://127.0.0.1:8000/v1",
            token="runner-test-secret",
            dry_run=True,
        )
        self.engine = runner_server.RunnerEngine(cfg)
        self.httpd = ThreadingHTTPServer(("127.0.0.1", 0), runner_server.make_handler(self.engine))
        self.port = self.httpd.server_address[1]
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)
        self.thread.start()

    def tearDown(self) -> None:
        self.httpd.shutdown()
        self.httpd.server_close()
        self.tmp.cleanup()

    def _request(self, method: str, path: str, body: dict | None = None, token: str | None = "runner-test-secret"):
        data = json.dumps(body).encode("utf-8") if body is not None else None
        headers = {"Content-Type": "application/json"} if data is not None else {}
        if token:
            headers["Authorization"] = f"Bearer {token}"
        req = urllib.request.Request(f"http://127.0.0.1:{self.port}{path}", data=data, method=method, headers=headers)
        with urllib.request.urlopen(req, timeout=5) as resp:
            return resp.status, json.loads(resp.read().decode("utf-8"))

    def test_rejects_unauthorized_calls(self) -> None:
        with self.assertRaises(urllib.error.HTTPError) as ctx:
            self._request("GET", "/health", token="wrong")
        self.assertEqual(ctx.exception.code, 401)

    def test_dry_run_lifecycle_submit_poll_artifact_and_serve(self) -> None:
        code, submitted = self._request(
            "POST",
            "/jobs",
            {
                "base_model": "Qwen/Qwen2.5-7B-Instruct",
                "method": "lora",
                "dataset": '{"messages":[{"role":"user","content":"hi"}]}\n',
                "dataset_hash": "deadbeef12345678",
            },
        )
        self.assertEqual(code, 200)
        job_id = submitted["id"]

        # Wait briefly for the dry-run worker thread to complete.
        state = None
        for _ in range(30):
            _, state = self._request("GET", f"/jobs/{job_id}")
            if state["state"] == "done":
                break
            time.sleep(0.05)
        self.assertIsNotNone(state)
        self.assertEqual(state["state"], "done")
        self.assertEqual(state["progress"], 1.0)

        _, artifact = self._request("GET", f"/jobs/{job_id}/artifact")
        self.assertIn("deadbeef", artifact["artifact"])
        self.assertTrue(Path(artifact["path"]).is_dir())

        _, served = self._request("POST", "/serve", {"artifact": artifact["artifact"]})
        self.assertEqual(served["url"], "http://127.0.0.1:8000/v1")
        self.assertEqual(served["model"], artifact["artifact"])


class StartingTests(unittest.TestCase):
    """Without a token the runner starts only where nobody but this machine reaches it."""

    def start(self, **env: str) -> tuple[int, str, list]:
        listening: list = []

        class Server:
            def __init__(self, address, handler) -> None:
                listening.append(address)

            def serve_forever(self) -> None:
                pass

        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(runner_server, "ThreadingHTTPServer", Server):
            kept = {k: v for k, v in os.environ.items() if not k.startswith("SEPIA_RUNNER_")}
            with mock.patch.dict(os.environ, {**kept, "SEPIA_RUNNER_WORK_DIR": tmp, **env}, clear=True):
                said = io.StringIO()
                with contextlib.redirect_stderr(said):
                    code = runner_server.main()
        return code, said.getvalue(), listening

    def test_it_wont_start_without_a_token_where_others_reach_it(self) -> None:
        for env in ({"SEPIA_RUNNER_HOST": "0.0.0.0"}, {"SEPIA_RUNNER_HOST": "192.0.2.7", "SEPIA_RUNNER_TOKEN": "  "}):
            code, said, listening = self.start(**env)
            self.assertEqual((code, listening), (2, []), env)
            self.assertIn("Set SEPIA_RUNNER_TOKEN", said)

    def test_it_starts_with_a_token_or_on_this_machine_alone(self) -> None:
        self.assertEqual(self.start()[2], [("127.0.0.1", 8090)])
        self.assertEqual(self.start(SEPIA_RUNNER_HOST="127.0.0.1")[0], 0)
        code, said, listening = self.start(SEPIA_RUNNER_HOST="0.0.0.0", SEPIA_RUNNER_TOKEN="runner-test-secret")
        self.assertEqual((code, listening), (0, [("0.0.0.0", 8090)]))
        self.assertNotIn("runner-test-secret", said)


if __name__ == "__main__":
    unittest.main()
