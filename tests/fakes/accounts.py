"""Google Drive, Gmail, OneDrive and Microsoft 365 as a person signs in to them, each on its own port. Its first line is
{"gdrive": port, "gmail": port, "onedrive": port, "m365": port, "folder": id, "clients": {...}}, and it runs until stdin
closes. On the port `desk`, a test posts `/<fake>/expire`, `refuse`, `untick` (a scope as the body) or `reset`.

    py -3 tests/fakes/accounts.py
"""

from __future__ import annotations

import importlib.util
import json
import socket
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent


def _fake(name: str):
    spec = importlib.util.spec_from_file_location(f"fake_{name}", HERE / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


FAKES = {name: _fake(name) for name in ("gdrive", "gmail", "onedrive", "m365")}
workbook = _fake("workbook")
folder = ""


def seed():
    global folder
    book = workbook.workbook({"Prices": [["sku", "price"], ["BR-1", 12], ["BR-2", 15]]})
    for name, fake in FAKES.items():
        fake.reset()
        fake.desk.rotate = name in ("onedrive", "m365")
    folder = FAKES["gdrive"].add_folder("Lists")
    FAKES["gdrive"].add_file("prices.xlsx", book, folder, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
    FAKES["onedrive"].put_file("Lists/prices.xlsx", book, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")


class Control(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

    def do_POST(self):
        said = self.rfile.read(int(self.headers.get("Content-Length") or 0)).decode("utf-8")
        _, name, what = self.path.split("/")
        desk = FAKES[name].desk
        if what == "expire":
            desk.expire_access()
        elif what == "refuse":
            desk.refuse = True
        elif what == "untick":
            desk.unticked = {said}
        elif what == "reset":
            seed()
        self.send_response(200)
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"{}")


class Newer(ThreadingHTTPServer):
    address_family = socket.AF_INET6


def main() -> int:
    seed()
    ports = {}
    for name, handler in [*((n, f.Handler) for n, f in FAKES.items()), ("desk", Control)]:
        server = ThreadingHTTPServer(("127.0.0.1", 0), handler)
        server.daemon_threads = True
        threading.Thread(target=server.serve_forever, daemon=True).start()
        # A caller told `localhost` tries the newer address first, and on Windows waits two seconds for no answer.
        if socket.has_ipv6:
            try:
                newer = Newer(("::1", server.server_address[1]), handler)
                threading.Thread(target=newer.serve_forever, daemon=True).start()
            except OSError:
                pass
        ports[name] = server.server_address[1]
    print(json.dumps({**ports, "folder": folder, "clients": {n: f.CLIENT for n, f in FAKES.items()}}), flush=True)
    sys.stdin.read()
    return 0


if __name__ == "__main__":
    sys.exit(main())
