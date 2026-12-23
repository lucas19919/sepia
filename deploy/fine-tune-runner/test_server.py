import json
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request
from http.server import ThreadingHTTPServer
from pathlib import Path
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


if __name__ == "__main__":
    unittest.main()
